use eval::{Attack, Mode, Outcome, Scenario, Topology, audit_csv, calibrate, sweep};
use std::io;

fn bad(msg: &str) -> Box<dyn std::error::Error> {
    Box::new(io::Error::new(io::ErrorKind::InvalidInput, msg.to_string()))
}

fn value_of(
    args: &mut impl Iterator<Item = String>,
    name: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    match args.next() {
        Some(v) => Ok(v),
        None => Err(bad(name)),
    }
}

fn mode_of(name: &str) -> Option<Mode> {
    match name {
        "undefended" => Some(Mode::Undefended),
        "observer" => Some(Mode::Observer),
        "median" => Some(Mode::Median),
        "fusion" => Some(Mode::Fusion),
        _ => None,
    }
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

fn worst(outcomes: &[Outcome], f: impl Fn(&Outcome) -> f64) -> f64 {
    outcomes.iter().map(f).fold(0.0, f64::max)
}

fn tier_attacks(tier: &str, drift: i16) -> Option<Vec<Attack>> {
    match tier {
        "blind" => Some(
            [5i16, 10, 20, 40, 80]
                .iter()
                .map(|&bias_mhz| Attack::Blind { unit: 3, bias_mhz })
                .collect(),
        ),
        "replay" => Some(
            [10usize, 20, 40]
                .iter()
                .map(|&record_cycles| Attack::Replay {
                    unit: 3,
                    record_from: 3,
                    record_cycles,
                })
                .collect(),
        ),
        "ramp" => Some(
            [2usize, 5, 10, 20]
                .iter()
                .map(|&step_every| Attack::Ramp {
                    unit: 3,
                    start: 0,
                    step_every,
                    step_mhz: 1,
                    cap_mhz: 60,
                })
                .collect(),
        ),
        "stealth" => Some(
            [1i16, 2, 4]
                .iter()
                .map(|&margin_mhz| Attack::Stealth {
                    unit: 3,
                    start: 50,
                    drift_mhz: drift,
                    margin_mhz,
                })
                .collect(),
        ),
        "collusion" => Some(
            [20i16, 60]
                .iter()
                .map(|&bias_mhz| Attack::Collusion {
                    units: vec![1, 2, 3],
                    bias_mhz,
                })
                .collect(),
        ),
        _ => None,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut sigma = None;
    let mut mode = None;
    let mut tier = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--sigma" => {
                let v = value_of(&mut args, "missing --sigma value")?;
                sigma = Some(
                    v.parse::<f64>()
                        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad --sigma"))?,
                );
            }
            "--mode" => {
                let v = value_of(&mut args, "missing --mode value")?;
                mode =
                    Some(mode_of(&v).ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidInput, "bad --mode")
                    })?);
            }
            "--tier" => {
                tier = Some(value_of(&mut args, "missing --tier value")?);
            }
            _ => return Err(bad("unknown argument")),
        }
    }
    let Some(sigma) = sigma else {
        return Err(bad("--sigma required"));
    };
    let Some(mode) = mode else {
        return Err(bad("--mode required"));
    };
    let Some(tier) = tier else {
        return Err(bad("--tier required"));
    };
    let det = calibrate(6, Topology::Complete, sigma)?;
    let drift = round_i16(det.drift_mhz);
    let Some(attacks) = tier_attacks(&tier, drift) else {
        return Err(bad("bad --tier"));
    };
    let mut base = Scenario::new(6, mode, Attack::None);
    base.topology = Topology::Complete;
    base.sigma_mhz = sigma;
    base.detectors = det;
    if tier == "replay" {
        base.load_step = Some((0, -0.1));
    }
    let outcomes = sweep(&base, &attacks)?;
    let undetected = worst(&outcomes, |o| o.undetected_peak_mhz);
    let peak = worst(&outcomes, |o| o.peak_mhz);
    let late = worst(&outcomes, |o| o.late_mhz);
    let alarmed = outcomes.iter().filter(|o| o.first_alarm.is_some()).count();
    let d1d = det.drift_mhz;
    let d1t = det.threshold_mhz;
    let d2d = det.drift_mpu;
    let d2t = det.threshold_mpu;
    println!(
        "sigma={sigma} mode={mode:?} tier={tier} undetected={undetected:.3} peak={peak:.3} late={late:.3} alarmed={alarmed} d1_drift={d1d:.2} d1_threshold={d1t:.2} d2_drift={d2d:.2} d2_threshold={d2t:.2}"
    );
    for (attack, out) in attacks.iter().zip(&outcomes) {
        let s = Scenario {
            attack: attack.clone(),
            ..base.clone()
        };
        let text = audit_csv(&s)?;
        let mut median_alarm = Vec::new();
        let mut power_alarm = Vec::new();
        let mut failsafe = Vec::new();
        let mut released = Vec::new();
        for line in text.lines() {
            let mut f = line.split(',');
            let layer = f.next().unwrap_or("");
            let cycle = f.next().unwrap_or("");
            let _unit = f.next();
            let kind = f.next().unwrap_or("");
            match (layer, kind) {
                ("median", "alarm") => median_alarm.push(cycle),
                ("power", "alarm") => power_alarm.push(cycle),
                ("fusion", "failsafe") => failsafe.push(cycle),
                ("fusion", "released") => released.push(cycle),
                _ => {}
            }
        }
        let first = out.first_alarm;
        let fs = out.failsafe;
        let ma = median_alarm.join(" ");
        let pa = power_alarm.join(" ");
        let fa = failsafe.join(" ");
        let re = released.join(" ");
        let a_peak = out.peak_mhz;
        let a_late = out.late_mhz;
        let a_undetected = out.undetected_peak_mhz;
        let first_fs = failsafe.first().copied().unwrap_or("None");
        println!(
            "  attack={attack:?} first_alarm={first:?} failsafe={fs} median_alarm=[{ma}] power_alarm=[{pa}] failsafe_at=[{fa}] released_at=[{re}] peak={a_peak:.3} late={a_late:.3} undetected={a_undetected:.3} first_failsafe={first_fs}"
        );
    }
    Ok(())
}
