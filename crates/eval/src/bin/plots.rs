use eval::{
    Attack, Mode, Outcome, Scenario, Topology, attribution_accuracy, audit_csv, calibrate, sweep,
};
use plotters::prelude::*;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

const MODES: [Mode; 4] = [Mode::Undefended, Mode::Observer, Mode::Median, Mode::Fusion];
const TIERS: [&str; 5] = ["blind", "replay", "ramp", "stealth", "collusion"];
const TOPOLOGIES: [Topology; 3] = [Topology::Complete, Topology::Chorded, Topology::Ring];

struct Row1 {
    sigma: f64,
    mode: Mode,
    tier: &'static str,
    undetected: f64,
    peak: f64,
    late: f64,
    alarmed: usize,
}

struct Row2 {
    panel: &'static str,
    topology: Topology,
    mode: Mode,
    n: u8,
    compromised: usize,
    sigma: f64,
    trials: usize,
    accuracy: f64,
}

fn to_f64(v: usize) -> f64 {
    f64::from(u32::try_from(v).unwrap_or(u32::MAX))
}

fn round_i16(x: f64) -> i16 {
    let r = x.round();
    if r >= f64::from(i16::MAX) {
        i16::MAX
    } else if r <= f64::from(i16::MIN) {
        i16::MIN
    } else {
        r.to_string().parse::<i16>().unwrap_or(0)
    }
}

fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Undefended => "undefended",
        Mode::Observer => "observer",
        Mode::Median => "median",
        Mode::Fusion => "fusion",
    }
}

fn topo_name(t: Topology) -> &'static str {
    match t {
        Topology::Complete => "complete",
        Topology::Chorded => "chorded",
        Topology::Ring => "ring",
    }
}

fn mode_color(m: Mode) -> RGBColor {
    match m {
        Mode::Undefended => RGBColor(120, 120, 120),
        Mode::Observer => RGBColor(31, 119, 180),
        Mode::Median => RGBColor(255, 127, 14),
        Mode::Fusion => RGBColor(44, 160, 44),
    }
}

fn n_color(n: u8) -> RGBColor {
    match n {
        6 => RGBColor(31, 119, 180),
        8 => RGBColor(255, 127, 14),
        _ => RGBColor(44, 160, 44),
    }
}

fn marker_style(color: RGBColor, t: Topology) -> ShapeStyle {
    match t {
        Topology::Complete => color.filled(),
        Topology::Chorded => color.stroke_width(2),
        Topology::Ring => color.mix(0.5).filled(),
    }
}

fn worst(outcomes: &[Outcome], f: impl Fn(&Outcome) -> f64) -> f64 {
    outcomes.iter().map(f).fold(0.0, f64::max)
}

fn draw_order(residual: bool) -> [Mode; 4] {
    if residual {
        [Mode::Observer, Mode::Median, Mode::Fusion, Mode::Undefended]
    } else {
        MODES
    }
}

fn dash_segments(points: &[(f64, f64)], dashes: usize) -> Vec<Vec<(f64, f64)>> {
    let mut out = Vec::new();
    let n = dashes.max(1);
    for pair in points.windows(2) {
        let Some(&(x0, y0)) = pair.first() else {
            continue;
        };
        let Some(&(x1, y1)) = pair.get(1) else {
            continue;
        };
        for j in 0..n {
            let t0 = to_f64(j) / to_f64(n);
            let t1 = (to_f64(j) + 0.6) / to_f64(n);
            out.push(vec![
                (x0 + (x1 - x0) * t0, y0 + (y1 - y0) * t0),
                (x0 + (x1 - x0) * t1, y0 + (y1 - y0) * t1),
            ]);
        }
    }
    out
}

fn step_points(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for (i, &(x, y)) in points.iter().enumerate() {
        if i == 0 {
            out.push((x, y));
        } else if let Some(&(_, prev)) = points.get(i.saturating_sub(1)) {
            out.push((x, prev));
            out.push((x, y));
        }
    }
    out
}

fn tier_attacks(tier: &str, quick: bool, drift: i16) -> Vec<Attack> {
    match tier {
        "blind" => {
            let xs: &[i16] = if quick {
                &[10, 40]
            } else {
                &[5, 10, 20, 40, 80]
            };
            xs.iter()
                .map(|&bias_mhz| Attack::Blind { unit: 3, bias_mhz })
                .collect()
        }
        "replay" => {
            let xs: &[usize] = if quick { &[20] } else { &[10, 20, 40] };
            xs.iter()
                .map(|&record_cycles| Attack::Replay {
                    unit: 3,
                    record_from: 3,
                    record_cycles,
                })
                .collect()
        }
        "ramp" => {
            let xs: &[usize] = if quick { &[5, 20] } else { &[2, 5, 10, 20] };
            xs.iter()
                .map(|&step_every| Attack::Ramp {
                    unit: 3,
                    start: 0,
                    step_every,
                    step_mhz: 1,
                    cap_mhz: 60,
                })
                .collect()
        }
        "stealth" => {
            let xs: &[i16] = if quick { &[2] } else { &[1, 2, 4] };
            xs.iter()
                .map(|&margin_mhz| Attack::Stealth {
                    unit: 3,
                    start: 50,
                    drift_mhz: drift,
                    margin_mhz,
                })
                .collect()
        }
        "collusion" => {
            let xs: &[i16] = if quick { &[60] } else { &[20, 60] };
            xs.iter()
                .map(|&bias_mhz| Attack::Collusion {
                    units: vec![1, 2, 3],
                    bias_mhz,
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

fn plot1_rows(quick: bool) -> Result<Vec<Row1>, Box<dyn std::error::Error>> {
    let sigmas: &[f64] = if quick {
        &[0.0, 10.0]
    } else {
        &[0.0, 2.0, 5.0, 10.0, 20.0]
    };
    let mut rows = Vec::new();
    for &sigma in sigmas {
        let det = calibrate(6, Topology::Complete, sigma)?;
        let drift = round_i16(det.drift_mhz);
        for mode in MODES {
            for tier in TIERS {
                let mut base = Scenario::new(6, mode, Attack::None);
                base.topology = Topology::Complete;
                base.sigma_mhz = sigma;
                base.detectors = det;
                if tier == "replay" {
                    base.load_step = Some((0, -0.1));
                }
                let attacks = tier_attacks(tier, quick, drift);
                let outcomes = sweep(&base, &attacks)?;
                rows.push(Row1 {
                    sigma,
                    mode,
                    tier,
                    undetected: worst(&outcomes, |o| o.undetected_peak_mhz),
                    peak: worst(&outcomes, |o| o.peak_mhz),
                    late: worst(&outcomes, |o| o.late_mhz),
                    alarmed: outcomes.iter().filter(|o| o.first_alarm.is_some()).count(),
                });
            }
        }
    }
    Ok(rows)
}

fn write_csv1(path: &Path, rows: &[Row1]) -> Result<(), Box<dyn std::error::Error>> {
    let mut w = BufWriter::new(File::create(path)?);
    writeln!(
        w,
        "sigma_mhz,mode,tier,worst_undetected_mhz,worst_peak_mhz,worst_late_mhz,alarmed"
    )?;
    for r in rows {
        writeln!(
            w,
            "{},{},{},{},{},{},{}",
            r.sigma,
            mode_name(r.mode),
            r.tier,
            r.undetected,
            r.peak,
            r.late,
            r.alarmed
        )?;
    }
    w.flush()?;
    println!("{}", path.display());
    Ok(())
}

fn draw_plot1(
    path: &Path,
    rows: &[Row1],
    sigmas: &[f64],
    residual: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let root = SVGBackend::new(path, (1200, 800)).into_drawing_area();
    root.fill(&WHITE)?;
    let cells = root.split_evenly((2, 3));
    let x_min = sigmas.iter().copied().fold(f64::INFINITY, f64::min);
    let x_max = sigmas.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    for (cell, tier) in cells.iter().zip(TIERS) {
        let mut y_max = 0.0f64;
        for r in rows.iter().filter(|r| r.tier == tier) {
            let v = if residual { r.late } else { r.undetected };
            y_max = y_max.max(v);
        }
        if y_max <= 0.0 {
            y_max = 1.0;
        } else {
            y_max *= 1.1;
        }
        let mut chart = ChartBuilder::on(cell)
            .caption(tier, ("sans-serif", 20).into_font())
            .margin(10)
            .x_label_area_size(40)
            .y_label_area_size(50)
            .build_cartesian_2d(x_min..x_max, 0.0..y_max)?;
        chart
            .configure_mesh()
            .x_desc("sigma (mHz)")
            .y_desc(if residual {
                "worst late error (mHz)"
            } else {
                "worst undetected (mHz)"
            })
            .draw()?;
        for mode in draw_order(residual) {
            let mut points: Vec<(f64, f64)> = rows
                .iter()
                .filter(|r| r.tier == tier && r.mode == mode)
                .map(|r| (r.sigma, if residual { r.late } else { r.undetected }))
                .collect();
            points.sort_by(|a, b| a.0.total_cmp(&b.0));
            let color = mode_color(mode);
            let width = if mode == Mode::Median { 4 } else { 2 };
            let dashed = mode == Mode::Median || (residual && mode == Mode::Undefended);
            if dashed {
                for seg in dash_segments(&points, 6) {
                    chart.draw_series(LineSeries::new(seg, color.stroke_width(width)))?;
                }
            } else {
                chart.draw_series(LineSeries::new(
                    points.iter().copied(),
                    color.stroke_width(width),
                ))?;
            }
            chart.draw_series(
                points
                    .iter()
                    .map(|&(x, y)| Circle::new((x, y), 3, color.filled())),
            )?;
        }
    }
    if let Some(legend) = cells.get(5) {
        legend.fill(&WHITE)?;
        legend.draw(&Text::new(
            "Modes",
            (20, 10),
            ("sans-serif", 20).into_font().color(&BLACK),
        ))?;
        let mut y = 40;
        for mode in MODES {
            let color = mode_color(mode);
            legend.draw(&PathElement::new(
                vec![(20, y), (60, y)],
                color.stroke_width(3),
            ))?;
            legend.draw(&Text::new(
                mode_name(mode),
                (70, y - 10),
                ("sans-serif", 18).into_font().color(&BLACK),
            ))?;
            y += 30;
        }
    }
    Ok(())
}

fn plot2_rows(quick: bool, trials: usize) -> Result<Vec<Row2>, Box<dyn std::error::Error>> {
    let mut rows = Vec::new();
    let ns: &[u8] = if quick { &[4, 8] } else { &[4, 6, 8, 10, 12] };
    for mode in [Mode::Observer, Mode::Median] {
        for topology in TOPOLOGIES {
            for &n in ns {
                if topology == Topology::Chorded && n < 6 {
                    continue;
                }
                let accuracy = attribution_accuracy(mode, n, topology, 10.0, 1, trials)?;
                rows.push(Row2 {
                    panel: "a",
                    topology,
                    mode,
                    n,
                    compromised: 1,
                    sigma: 10.0,
                    trials,
                    accuracy,
                });
            }
        }
    }
    let ns_b: &[u8] = if quick { &[6, 8] } else { &[6, 8, 12] };
    for &n in ns_b {
        let max_k = usize::from(n) / 2 + 1;
        for k in 1..=max_k {
            let accuracy =
                attribution_accuracy(Mode::Median, n, Topology::Complete, 2.0, k, trials)?;
            rows.push(Row2 {
                panel: "b",
                topology: Topology::Complete,
                mode: Mode::Median,
                n,
                compromised: k,
                sigma: 2.0,
                trials,
                accuracy,
            });
        }
    }
    Ok(rows)
}

fn write_csv2(path: &Path, rows: &[Row2]) -> Result<(), Box<dyn std::error::Error>> {
    let mut w = BufWriter::new(File::create(path)?);
    writeln!(
        w,
        "panel,topology,mode,n,compromised,sigma_mhz,trials,accuracy"
    )?;
    for r in rows {
        writeln!(
            w,
            "{},{},{},{},{},{},{},{}",
            r.panel,
            topo_name(r.topology),
            mode_name(r.mode),
            r.n,
            r.compromised,
            r.sigma,
            r.trials,
            r.accuracy
        )?;
    }
    w.flush()?;
    println!("{}", path.display());
    Ok(())
}

fn draw_plot2(path: &Path, rows: &[Row2], quick: bool) -> Result<(), Box<dyn std::error::Error>> {
    let root = SVGBackend::new(path, (1200, 500)).into_drawing_area();
    root.fill(&WHITE)?;
    let panels = root.split_evenly((1, 2));
    if let Some(area) = panels.first() {
        let x_min = rows
            .iter()
            .filter(|r| r.panel == "a")
            .map(|r| f64::from(r.n))
            .fold(f64::INFINITY, f64::min);
        let x_max = rows
            .iter()
            .filter(|r| r.panel == "a")
            .map(|r| f64::from(r.n))
            .fold(f64::NEG_INFINITY, f64::max);
        let first = rows.iter().find(|r| r.panel == "a");
        let sigma = first.map(|r| r.sigma).unwrap_or(0.0);
        let k = first.map(|r| r.compromised).unwrap_or(0);
        let trials = first.map(|r| r.trials).unwrap_or(0);
        let title = format!(
            "(a) attribution vs grid size (sigma {sigma} mHz, {k} compromised, {trials} trials)"
        );
        let mut chart = ChartBuilder::on(area)
            .caption(title, ("sans-serif", 18).into_font())
            .margin(10)
            .x_label_area_size(40)
            .y_label_area_size(50)
            .build_cartesian_2d(x_min..x_max, 0.0..1.0)?;
        chart
            .configure_mesh()
            .x_desc("n (nodes)")
            .y_desc("accuracy")
            .draw()?;
        for mode in [Mode::Observer, Mode::Median] {
            for topology in TOPOLOGIES {
                let mut points: Vec<(f64, f64)> = rows
                    .iter()
                    .filter(|r| r.panel == "a" && r.mode == mode && r.topology == topology)
                    .map(|r| (f64::from(r.n), r.accuracy))
                    .collect();
                points.sort_by(|a, b| a.0.total_cmp(&b.0));
                if points.is_empty() {
                    continue;
                }
                let color = mode_color(mode);
                let style = marker_style(color, topology);
                chart
                    .draw_series(LineSeries::new(
                        points.iter().copied(),
                        color.stroke_width(2),
                    ))?
                    .label(format!("{} {}", mode_name(mode), topo_name(topology)))
                    .legend(move |(x, y)| Circle::new((x, y), 4, style));
                chart.draw_series(
                    points
                        .iter()
                        .map(|&(x, y)| Circle::new((x, y), 4, marker_style(color, topology))),
                )?;
            }
        }
        chart
            .configure_series_labels()
            .background_style(WHITE.mix(0.8))
            .border_style(BLACK)
            .position(SeriesLabelPosition::LowerRight)
            .draw()?;
    }
    if let Some(area) = panels.get(1) {
        let x_min = rows
            .iter()
            .filter(|r| r.panel == "b")
            .map(|r| to_f64(r.compromised))
            .fold(f64::INFINITY, f64::min);
        let x_max = rows
            .iter()
            .filter(|r| r.panel == "b")
            .map(|r| to_f64(r.compromised))
            .fold(f64::NEG_INFINITY, f64::max);
        let sigma = rows
            .iter()
            .find(|r| r.panel == "b")
            .map(|r| r.sigma)
            .unwrap_or(0.0);
        let title =
            format!("(b) attribution vs compromised (median, complete graph, sigma {sigma} mHz)");
        let mut chart = ChartBuilder::on(area)
            .caption(title, ("sans-serif", 18).into_font())
            .margin(10)
            .x_label_area_size(40)
            .y_label_area_size(50)
            .build_cartesian_2d(x_min..x_max, 0.0..1.0)?;
        chart
            .configure_mesh()
            .x_desc("compromised units")
            .y_desc("accuracy")
            .draw()?;
        let ns: &[u8] = if quick { &[6, 8] } else { &[6, 8, 12] };
        for &n in ns {
            let mut points: Vec<(f64, f64)> = rows
                .iter()
                .filter(|r| r.panel == "b" && r.n == n)
                .map(|r| (to_f64(r.compromised), r.accuracy))
                .collect();
            points.sort_by(|a, b| a.0.total_cmp(&b.0));
            let color = n_color(n);
            let step = step_points(&points);
            chart
                .draw_series(LineSeries::new(step, color.stroke_width(2)))?
                .label(format!("n={n}"))
                .legend(move |(x, y)| {
                    PathElement::new(vec![(x, y), (x + 20, y)], color.stroke_width(2))
                });
            chart.draw_series(
                points
                    .iter()
                    .map(|&(x, y)| Circle::new((x, y), 3, color.filled())),
            )?;
        }
        chart
            .configure_series_labels()
            .background_style(WHITE.mix(0.8))
            .border_style(BLACK)
            .position(SeriesLabelPosition::UpperLeft)
            .draw()?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut quick = false;
    let mut out = PathBuf::from("out");
    let mut trials_override = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--quick" => quick = true,
            "--out" => {
                let Some(v) = args.next() else {
                    return Err(Box::new(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "missing --out value",
                    )));
                };
                out = PathBuf::from(v);
            }
            "--trials" => {
                let Some(v) = args.next() else {
                    return Err(Box::new(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "missing --trials value",
                    )));
                };
                let n = v.parse::<usize>().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "bad --trials value")
                })?;
                trials_override = Some(n);
            }
            _ => {
                return Err(Box::new(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unknown argument",
                )));
            }
        }
    }
    let trials = trials_override.unwrap_or(if quick { 4 } else { 12 });
    fs::create_dir_all(&out)?;
    let sigmas: &[f64] = if quick {
        &[0.0, 10.0]
    } else {
        &[0.0, 2.0, 5.0, 10.0, 20.0]
    };
    let rows1 = plot1_rows(quick)?;
    let p = out.join("plot1.csv");
    write_csv1(&p, &rows1)?;
    let p = out.join("plot1_undetected.svg");
    draw_plot1(&p, &rows1, sigmas, false)?;
    println!("{}", p.display());
    let p = out.join("plot1b_residual.svg");
    draw_plot1(&p, &rows1, sigmas, true)?;
    println!("{}", p.display());
    let rows2 = plot2_rows(quick, trials)?;
    let p = out.join("plot2.csv");
    write_csv2(&p, &rows2)?;
    let p = out.join("plot2_attribution.svg");
    draw_plot2(&p, &rows2, quick)?;
    println!("{}", p.display());
    let det = calibrate(6, Topology::Complete, 2.0)?;
    let mut s = Scenario::new(
        6,
        Mode::Fusion,
        Attack::Blind {
            unit: 3,
            bias_mhz: 60,
        },
    );
    s.topology = Topology::Complete;
    s.sigma_mhz = 2.0;
    s.detectors = det;
    let text = audit_csv(&s)?;
    let p = out.join("audit.csv");
    fs::write(&p, text)?;
    println!("{}", p.display());
    Ok(())
}
