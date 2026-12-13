# Forged-Measurement Defence for Modbus/TCP Microgrid Control

A Rust simulation of a microgrid secondary frequency controller that polls generator units over a hand-written Modbus/TCP codec. Five attacker tiers forge the frequency readings; three defenders detect the forgery, identify the forged unit, correct the reading and log the correction. The study reports where these defences work and where they fail.

Full report: [docs/README.md](docs/README.md)

## Principal results

Six units, complete graph, measurement noise 0–20 mHz.

- **Detection does not imply mitigation.** The model-based observer alarms in every attacker tier, but its late-time frequency error equals the undefended error in all 25 tier–noise cases.
- **Attribution has a majority limit.** The median-based defender identifies the forged units exactly while fewer than half are forged, and fails at half.
- **Fusion limits collusion.** Combining both defenders cuts the late error of a three-of-six collusion from 30 mHz to 2.0 mHz at zero noise and 11.6 mHz at 10 mHz noise.
- **The fail-safe has a cost.** When it starts early in a run, its fixed 100-cycle rollback probably undoes the response to a legitimate load step, producing peaks of 34–45 mHz in four of five replay cases (not yet isolated by a rollback-depth sweep).

![Worst late error against noise, one panel per attacker tier](docs/figures/plot1b_residual.svg)

![Attribution accuracy against grid size and against number of forged units](docs/figures/plot2_attribution.svg)

## Repository layout

| crate | content |
|---|---|
| `modbus` | Modbus/TCP codec: function codes 3, 6 and 16, exception responses, MBAP stream framer. No Modbus library is used. |
| `plant` | Phasor-level swing-equation grid, RK4 integrator, seeded PCG32 random streams. |
| `nodes` | Register-level units, the bank of units, the polling master and the `Link` trait. |
| `sim` | Closed loop of plant, units, master and wire. |
| `attacker` | Blind bias, replay, ramp, stealth and collusion tiers. |
| `defender` | Median detector with CUSUM, power-residual observer, fusion with fail-safe, median/MAD smoother, trusted-unit detector. |
| `eval` | Scenarios, calibration, metrics, and the `plots` and `cell` binaries. |

Attackers and defenders are decorators around one byte-level `Link`: master, defender, attacker, bank of units. Transport is in memory.

## Build, test and reproduce

```
cargo test --workspace --release
cargo run --release -p eval --bin plots -- --out out --trials 100
cp out/plot1.csv out/plot2.csv out/audit.csv out/plot1_undetected.svg out/plot1b_residual.svg out/plot2_attribution.svg docs/figures/
python3 tools/make_tables.py
```

Without `--trials`, the attribution experiment uses 12 trials; the committed results use 100. `tools/make_tables.py` needs only the standard library; `tools/gen_pcap.py` (the Wireshark check) needs `scapy`. Results were produced with Rust 1.97.0; the declared minimum is 1.88.

## Limitations

In-memory transport without timing, a lossless plant with identical units, noise on frequency readings only, one seed per point in the error experiment, and a perfectly known model for the observer. Section 7 of the report lists them in full.

## AI assistance

The scope, designs and evaluation plan were defined by the author, who also ran all experiments. AI assistants (Claude and Qwen) were used for specifications, tests, code and text.

## Licence

MIT OR Apache-2.0, at your option. See `LICENSE-MIT` and `LICENSE-APACHE`.
