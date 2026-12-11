use eval::{
    Attack, Detectors, Error, Mode, Scenario, Topology, attribution_accuracy, audit_csv, calibrate,
    run, sweep, worst_undetected,
};

fn scenario(mode: Mode, attack: Attack, sigma_mhz: f64) -> Scenario {
    let mut s = Scenario::new(6, mode, attack);
    s.sigma_mhz = sigma_mhz;
    s
}

fn blind(unit: u8, bias_mhz: i16) -> Attack {
    Attack::Blind { unit, bias_mhz }
}

const ALL_MODES: [Mode; 4] = [Mode::Undefended, Mode::Observer, Mode::Median, Mode::Fusion];

#[test]
fn a_clean_noiseless_run_is_identical_to_its_twin_in_every_mode() {
    for mode in ALL_MODES {
        let mut s = scenario(mode, Attack::None, 0.0);
        s.load_step = Some((100, -0.1));
        let out = run(&s).expect("run");
        assert_eq!(out.peak_mhz, 0.0, "{mode:?}");
        assert_eq!(out.late_mhz, 0.0, "{mode:?}");
        assert_eq!(out.undetected_peak_mhz, 0.0, "{mode:?}");
        assert_eq!(out.first_alarm, None, "{mode:?}");
        assert!(out.flagged_units.is_empty(), "{mode:?}");
        assert!(!out.failsafe, "{mode:?}");
        assert_eq!(out.corrections, 0, "{mode:?}");
    }
}

#[test]
fn a_clean_noisy_run_raises_nothing_in_any_defended_mode() {
    for mode in [Mode::Observer, Mode::Median, Mode::Fusion] {
        let mut s = scenario(mode, Attack::None, 2.0);
        s.load_step = Some((100, -0.1));
        let out = run(&s).expect("run");
        assert_eq!(out.first_alarm, None, "{mode:?}");
        assert!(out.flagged_units.is_empty(), "{mode:?}");
        assert!(!out.failsafe, "{mode:?}");
        assert!(out.peak_mhz <= 1.0, "{mode:?} peak {}", out.peak_mhz);
    }
}

#[test]
fn an_undefended_blind_bias_costs_bias_over_n_and_is_never_detected() {
    let out = run(&scenario(Mode::Undefended, blind(3, 60), 0.0)).expect("run");
    assert!(
        (9.0..=11.0).contains(&out.peak_mhz),
        "peak {}",
        out.peak_mhz
    );
    assert!(
        (9.0..=11.0).contains(&out.late_mhz),
        "late {}",
        out.late_mhz
    );
    assert_eq!(out.undetected_peak_mhz, out.peak_mhz);
    assert_eq!(out.first_alarm, None);
    assert!(out.flagged_units.is_empty());
    assert!(!out.failsafe);
}

#[test]
fn the_steady_state_cost_of_a_blind_bias_does_not_depend_on_topology() {
    for topology in [Topology::Complete, Topology::Chorded, Topology::Ring] {
        let mut s = scenario(Mode::Undefended, blind(3, 60), 0.0);
        s.topology = topology;
        let out = run(&s).expect("run");
        assert!(
            (9.0..=11.0).contains(&out.late_mhz),
            "{topology:?} late {}",
            out.late_mhz
        );
    }
}

#[test]
fn the_median_defender_flags_fixes_and_logs_a_single_forgery() {
    let out = run(&scenario(Mode::Median, blind(3, 60), 2.0)).expect("run");
    let first = out.first_alarm.expect("alarm");
    assert!(first <= 6, "first {first}");
    assert_eq!(out.flagged_units, vec![3]);
    assert!(out.corrections >= 10, "corrections {}", out.corrections);
    assert!(out.late_mhz <= 1.5, "late {}", out.late_mhz);
    assert!(
        out.undetected_peak_mhz <= 3.0,
        "undetected {}",
        out.undetected_peak_mhz
    );
    assert!(!out.failsafe);
}

#[test]
fn the_observer_detects_and_attributes_but_does_not_fix() {
    let out = run(&scenario(Mode::Observer, blind(3, 60), 2.0)).expect("run");
    let first = out.first_alarm.expect("alarm");
    assert!(first <= 12, "first {first}");
    assert_eq!(out.flagged_units, vec![3]);
    assert_eq!(out.corrections, 0);
    assert!(out.late_mhz >= 8.0, "late {}", out.late_mhz);
    assert!(out.undetected_peak_mhz <= out.peak_mhz);
    assert!(!out.failsafe);
}

#[test]
fn fusion_fails_safe_where_the_median_alone_cannot_help() {
    let attack = Attack::Collusion {
        units: vec![1, 2, 3],
        bias_mhz: 60,
    };
    let fused = run(&scenario(Mode::Fusion, attack.clone(), 2.0)).expect("run");
    assert!(fused.failsafe);
    assert!(fused.late_mhz <= 5.0, "late {}", fused.late_mhz);
    let median = run(&scenario(Mode::Median, attack, 2.0)).expect("run");
    assert!(!median.failsafe);
    assert!(median.late_mhz >= 25.0, "late {}", median.late_mhz);
}

#[test]
fn sweep_returns_one_outcome_per_attack_in_order() {
    let base = scenario(Mode::Median, Attack::None, 2.0);
    let attacks = [blind(3, 20), blind(3, 60), blind(2, 40)];
    let swept = sweep(&base, &attacks).expect("sweep");
    assert_eq!(swept.len(), 3);
    for (attack, got) in attacks.iter().zip(&swept) {
        let mut s = base.clone();
        s.attack = attack.clone();
        assert_eq!(&run(&s).expect("run"), got);
    }
}

#[test]
fn worst_undetected_is_the_maximum_over_the_sweep() {
    let base = scenario(Mode::Observer, Attack::None, 0.0);
    let attacks = [blind(3, 5), blind(3, 20), blind(3, 60)];
    let worst = worst_undetected(&base, &attacks).expect("worst");
    let swept = sweep(&base, &attacks).expect("sweep");
    let max = swept
        .iter()
        .map(|o| o.undetected_peak_mhz)
        .fold(0.0f64, f64::max);
    assert_eq!(worst, max);
}

#[test]
fn defending_never_raises_the_worst_undetected_error() {
    let attacks = [blind(3, 10), blind(3, 20), blind(3, 40), blind(3, 80)];
    let undefended =
        worst_undetected(&scenario(Mode::Undefended, Attack::None, 0.0), &attacks).expect("worst");
    assert!(undefended > 10.0, "undefended {undefended}");
    for mode in [Mode::Observer, Mode::Median, Mode::Fusion] {
        let defended =
            worst_undetected(&scenario(mode, Attack::None, 0.0), &attacks).expect("worst");
        assert!(defended <= undefended + 1e-9, "{mode:?} {defended}");
    }
}

#[test]
fn calibration_is_the_default_at_zero_noise_and_grows_with_noise() {
    let quiet = calibrate(6, Topology::Complete, 0.0).expect("calibrate");
    assert_eq!(quiet, Detectors::default());
    let mild = calibrate(6, Topology::Complete, 5.0).expect("calibrate");
    let loud = calibrate(6, Topology::Complete, 20.0).expect("calibrate");
    assert!(loud.drift_mhz > quiet.drift_mhz);
    assert!(loud.drift_mpu > quiet.drift_mpu);
    assert!(mild.drift_mhz <= loud.drift_mhz);
    assert!(mild.drift_mpu <= loud.drift_mpu);
    assert!((loud.threshold_mhz - 7.5 * loud.drift_mhz).abs() < 1e-9);
    assert!((loud.threshold_mpu - 4.0 * loud.drift_mpu).abs() < 1e-9);
    assert_eq!(loud.clear_after, quiet.clear_after);
    assert_eq!(loud.clear_after_mpu, quiet.clear_after_mpu);
}

#[test]
fn calibrated_detectors_stay_quiet_on_a_noisy_grid_where_the_defaults_do_not() {
    let tuned = calibrate(6, Topology::Complete, 20.0).expect("calibrate");
    for mode in [Mode::Median, Mode::Observer, Mode::Fusion] {
        let mut s = scenario(mode, Attack::None, 20.0);
        s.load_step = Some((50, -0.1));
        s.seed = 99;
        s.detectors = tuned;
        let out = run(&s).expect("run");
        assert_eq!(out.first_alarm, None, "{mode:?}");
        assert!(out.flagged_units.is_empty(), "{mode:?}");
        assert!(!out.failsafe, "{mode:?}");
    }
    let mut untuned = scenario(Mode::Median, Attack::None, 20.0);
    untuned.load_step = Some((50, -0.1));
    untuned.seed = 99;
    let out = run(&untuned).expect("run");
    assert!(out.first_alarm.is_some());
}

#[test]
fn a_ten_percent_model_error_in_the_adverse_direction_blinds_the_observer() {
    let mut adverse = scenario(Mode::Observer, blind(3, 20), 2.0);
    adverse.model_scale = (1.1, 0.9, 1.1);
    let out = run(&adverse).expect("run");
    assert_eq!(out.first_alarm, None);
    let mut benign = scenario(Mode::Observer, blind(3, 20), 2.0);
    benign.model_scale = (0.9, 1.1, 0.9);
    let out = run(&benign).expect("run");
    let first = out.first_alarm.expect("alarm");
    assert!(first <= 60, "first {first}");
}

#[test]
fn attribution_is_exact_for_one_forged_unit_at_low_noise() {
    let median =
        attribution_accuracy(Mode::Median, 6, Topology::Complete, 2.0, 1, 8).expect("accuracy");
    assert!(median >= 0.85, "median {median}");
    let observer =
        attribution_accuracy(Mode::Observer, 6, Topology::Complete, 2.0, 1, 8).expect("accuracy");
    assert!(observer >= 0.85, "observer {observer}");
    let none =
        attribution_accuracy(Mode::Undefended, 6, Topology::Complete, 2.0, 1, 8).expect("accuracy");
    assert_eq!(none, 0.0);
}

#[test]
fn attribution_collapses_once_half_the_grid_is_compromised() {
    let below =
        attribution_accuracy(Mode::Median, 8, Topology::Complete, 2.0, 3, 8).expect("accuracy");
    assert!(below >= 0.85, "below {below}");
    let half =
        attribution_accuracy(Mode::Median, 8, Topology::Complete, 2.0, 4, 8).expect("accuracy");
    assert!(half <= 0.2, "half {half}");
    let observer =
        attribution_accuracy(Mode::Observer, 8, Topology::Complete, 2.0, 2, 8).expect("accuracy");
    assert_eq!(observer, 0.0);
}

#[test]
fn bad_scenarios_are_rejected() {
    let good = scenario(Mode::Median, blind(3, 60), 2.0);
    let mut cases = Vec::new();
    let mut tiny = good.clone();
    tiny.n = 2;
    cases.push(tiny);
    let mut zero_unit = good.clone();
    zero_unit.attack = blind(0, 60);
    cases.push(zero_unit);
    let mut far_unit = good.clone();
    far_unit.attack = blind(7, 60);
    cases.push(far_unit);
    let mut empty_pack = good.clone();
    empty_pack.attack = Attack::Collusion {
        units: Vec::new(),
        bias_mhz: 60,
    };
    cases.push(empty_pack);
    let mut twice = good.clone();
    twice.attack = Attack::Collusion {
        units: vec![2, 2],
        bias_mhz: 60,
    };
    cases.push(twice);
    let mut no_ticks = good.clone();
    no_ticks.ticks = 0;
    cases.push(no_ticks);
    let mut negative_noise = good.clone();
    negative_noise.sigma_mhz = -1.0;
    cases.push(negative_noise);
    let mut late_step = good.clone();
    late_step.load_step = Some((good.ticks, -0.1));
    cases.push(late_step);
    for case in cases {
        assert_eq!(run(&case), Err(Error::BadScenario), "{case:?}");
    }
    let accuracy = |compromised: usize, trials: usize| {
        attribution_accuracy(
            Mode::Median,
            6,
            Topology::Complete,
            2.0,
            compromised,
            trials,
        )
    };
    assert_eq!(accuracy(0, 4), Err(Error::BadScenario));
    assert_eq!(accuracy(6, 4), Err(Error::BadScenario));
    assert_eq!(accuracy(1, 0), Err(Error::BadScenario));
}

#[test]
fn the_audit_log_lists_what_was_flagged_and_fixed() {
    let header = "layer,cycle,unit,kind,a,b";
    let quiet = audit_csv(&scenario(Mode::Undefended, blind(3, 60), 0.0)).expect("audit");
    assert_eq!(quiet.trim_end(), header);
    let median = audit_csv(&scenario(Mode::Median, blind(3, 60), 0.0)).expect("audit");
    let lines: Vec<&str> = median.lines().collect();
    assert_eq!(lines.first().copied(), Some(header));
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("median,") && l.contains(",3,alarm,"))
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("median,") && l.contains(",3,corrected,"))
    );
    let observer = audit_csv(&scenario(Mode::Observer, blind(3, 60), 0.0)).expect("audit");
    assert!(
        observer
            .lines()
            .any(|l| l.starts_with("power,") && l.contains(",3,alarm,"))
    );
    let fusion = audit_csv(&scenario(
        Mode::Fusion,
        Attack::Collusion {
            units: vec![1, 2, 3],
            bias_mhz: 60,
        },
        0.0,
    ))
    .expect("audit");
    assert!(
        fusion
            .lines()
            .any(|l| l.starts_with("fusion,") && l.contains(",failsafe,"))
    );
}
