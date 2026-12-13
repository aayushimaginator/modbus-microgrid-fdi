# Detecting, Attributing and Correcting Forged Frequency Measurements in a Modbus/TCP Microgrid

*A Rust simulation study of attacker tiers, defender design and failure modes*

Aayush Singh, Department of Electrical and Electronics Engineering, NIT Goa. December 2026.

## Abstract

This report studies forged frequency measurements in a simulated six-unit microgrid whose secondary frequency controller polls generator units over Modbus/TCP. The simulator is written in Rust and uses a hand-written Modbus codec. Five attacker tiers (blind bias, replay, ramp, stealth and collusion) are evaluated against three defenders: a median-based detector with a per-unit CUSUM that identifies, replaces and logs the forged reading; a model-based observer that alarms on a power residual and leaves traffic unaltered; and a fusion layer that combines the two and falls back to a held setpoint when the evidence cannot be pinned on a minority of units. At measurement noise between 0 and 20 mHz, four findings emerge. First, detection does not imply mitigation: the observer raises alarms in every tier, yet its late-time frequency error equals that of the undefended grid in all 25 tier–noise cases. Second, median-based attribution is exact while fewer than half of the units are forged and fails once half are. Third, fusion reduces the error under a three-of-six collusion from 30 mHz to 2.0 mHz without noise and to 11.6 mHz at 10 mHz noise. Fourth, the fusion fail-safe can add error: in four of the five replay cases, a fail-safe that started early in the run produced peaks of 34–45 mHz, and in the case analysed in detail the timing is consistent with a rollback reaching back past the response to a load step, although this was not isolated by varying the rollback depth. The limitations of the study, including single-seed sweeps and an in-memory transport, are stated explicitly.

## 1. Introduction

The base Modbus/TCP specification defines no authentication or integrity protection [1], [2]. An adversary able to alter packets between a controller and a field device can therefore forge the values on which the controller acts. In a microgrid whose secondary frequency controller regulates the average of several units' reported frequencies, a forged reading shifts the actual grid frequency, because the controller drives the forged average to its set point.

The study uses a closed-loop setting small enough to inspect and complete enough to exercise the whole defensive chain: a forgery is detected, the forged value is identified, the reading is corrected, and the correction is logged. Three questions are posed.

1. How large a frequency error can an attacker cause before any detector reports, and how does this depend on measurement noise and on the attacker's knowledge of the defence?
2. After an alarm, can the defender identify the forged unit, repair the reading and record the repair?
3. How do attribution and repair depend on the number of forged units, the size of the grid and its topology?

The contributions are as follows.

- A Rust workspace containing a hand-written Modbus/TCP codec (function codes 3, 6 and 16, exception responses, stream framing), a phasor-level plant, register-level units and a polling master. No Modbus library is used. The workspace has 220 automated tests.
- Five attacker tiers and three defenders, composed as decorators around one byte-level link so that any combination can be run.
- An evaluation harness that compares each run with an attack-free, undefended twin and calibrates the detectors for each noise level.
- Quantitative results that include the cases in which the defences fail: three of the principal findings are negative.

**Relation to resilient-control work.** Jamali, Sadabadi and Davari [3] protect the secondary control input and the controller states of a microgrid with virtual synchronous generators by adding ancillary controller dynamics, and they do so without attack detection. Their paper identifies attacks on measurement signals and on neighbour exchanges as future work. The present study addresses the measurement surface and follows the detect, attribute, correct and log route that their approach deliberately avoids. The two works differ in attack surface and are not compared numerically.

## 2. System

### 2.1 Plant and control loop

The grid has $n$ generator units. Unit $i$ has phase angle $\delta_i$ and frequency deviation $\omega_i$ (rad/s) from the nominal 50 Hz:

$$
\dot\delta_i = \omega_i, \qquad
M_i\,\dot\omega_i = P^{\mathrm{d}}_i + D_i\,\omega^{\mathrm{s}}_i - D_i\,\omega_i - \sum_{j} b_{ij}\sin(\delta_i-\delta_j),
$$

where $P^{\mathrm{d}}_i$ is the dispatch (per unit) and $\omega^{\mathrm{s}}_i$ is the secondary setpoint held in the unit's register, which adds $D_i\omega^{\mathrm{s}}_i$ to the unit's power injection. All units use $M = 0.0191$ and $D = 0.0637$, and every line has $b_{ij} = 10$. The model is integrated with a fourth-order Runge–Kutta step of 10 ms. Three topologies are used: *complete* (every pair connected), *chorded* (units at circular distance of at most two) and *ring* (distance one).

Each unit reports its frequency deviation in millihertz and its electrical power in milli-per-unit, both as signed 16-bit integers. Gaussian noise of standard deviation $\sigma$ (mHz) is added to each unit's frequency, drawn from a separate seeded PCG32 stream per unit, before the value is quantised to integer mHz. No noise is added to the power reading in any experiment reported here.

### 2.2 Modbus layer and register map

The codec encodes and decodes read-holding-registers (function 3), write-single-register (6) and write-multiple-registers (16) requests and responses, as well as exception responses, with the limits of 125 registers per read and 123 per write from the specification [1]. A stream framer reassembles frames from the TCP byte stream using the MBAP header [2]. Encoded frames were also checked against the Wireshark Modbus dissector, using `crates/modbus/examples/emit.rs` and `tools/gen_pcap.py`; this check is manual and is not part of the automated tests.

Each unit exposes three holding registers: register 0, frequency deviation in mHz (read-only); register 1, electrical power in milli-per-unit (read-only); and register 2, the secondary setpoint in mHz (read/write). The master polls every 10 simulation ticks (100 ms). It reads register 0 of every unit, runs an integral controller (gain 0.8, limit 1.5 Hz) that drives the mean of the reported frequency deviations to zero, and writes the resulting setpoint back to the units.

### 2.3 Composition

A `Link` is any component that accepts the bytes of a request and returns the bytes of a reply. The bank of units is a `Link`. Attackers and defenders are decorators: each wraps another `Link`, operates on the encoded bytes and is itself a `Link`. Every experiment uses the stack

$$
\text{master} \rightarrow \text{defender (optional)} \rightarrow \text{attacker (optional)} \rightarrow \text{bank of units},
$$

so a defender observes the traffic after forgery. An attacker rewrites the two bytes of register 0 in a read reply. Transport is in memory, without sockets or network timing.

## 3. Threat model and attacker tiers

The adversary can rewrite the reply to read requests on the wire between the master and one or more units. It forges the frequency reading (register 0) only; the plant, the power reading (register 1) and write traffic are untouched. The unforged power reading is what gives the observer an independent channel.

Table 1 lists the tiers in order of increasing attacker knowledge. The worst case over each tier's parameter sweep is reported in Section 6. A cycle is one master poll (100 ms).

**Table 1.** Attacker tiers and parameter sweeps.

| tier | forged units | behaviour and sweep |
| :--- | :--- | :--- |
| blind | unit 3 | constant bias of 5, 10, 20, 40 or 80 mHz |
| replay | unit 3 | records its replies from cycle 3 for 10, 20 or 40 cycles, then replays the recording cyclically |
| ramp | unit 3 | bias grows by 1 mHz every 2, 5, 10 or 20 cycles from cycle 0, capped at 60 mHz |
| stealth | unit 3 | from cycle 50, constant bias $\max(0, d - m)$, where $d$ is the calibrated drift of the median detector (rounded to mHz) and $m \in \{1, 2, 4\}$ mHz |
| collusion | units 1, 2 and 3 (3 of 6) | the same constant bias of 20 or 60 mHz on all three |

**Damage floor without defence.** If the master drives the mean of the reported readings to zero and a bias $b$ is added to $k$ of $N$ readings, the synchronous grid settles at a frequency error of $-kb/N$. Three units with 60 mHz in six give 30 mHz, and one unit capped at 60 mHz gives 10 mHz; the measured late errors without defence are 30.00 mHz and 10.0 mHz. For the largest blind bias, 80 mHz on one unit, the prediction is 13.3 mHz and the measured value is 13.45 mHz at zero noise, within 1 %.

## 4. Defenders

### 4.1 D1: median of the others with per-unit CUSUM

For each unit, the reference is the median of the other units' frequency readings. A one-sided CUSUM on the deviation of the unit's reading from this reference, with an allowance (drift) and a threshold, raises a latched alarm for that unit. While the alarm is active, the defender replaces the unit's reading in the reply that reaches the master with the reference. It logs the alarm, every correction (with the reading and the reference used) and the clearing of the alarm. The set of units under alarm constitutes its attribution.

The reference is trustworthy only while fewer than half of the other units are forged, which is the source of the limit examined in Section 6.3.

### 4.2 D2: observer on the power channel

The observer runs a linearised swing model of the grid with one unknown-input state per node. It forms a power innovation for each unit and applies a per-unit CUSUM to its absolute value (in milli-per-unit; default drift 100, threshold 400, alarm cleared after 40 cycles). It never alters traffic. The model uses the true grid parameters, so the results apply to a perfectly known model; a repository test (the observer test on a 10 % model error in the adverse direction) shows that such an error blinds it.

### 4.3 D3: fusion with a fail-safe

Fusion stacks the observer under D1. An alarm is *unattributed* when the observer is latched and D1 has flagged nobody, or has flagged half of the units or more. All experiments use the policy that trusts a flagged minority. When an alarm is unattributed, fusion enters a fail-safe: it substitutes for the master's write the oldest of the last 101 master-intended writes (a rollback depth of 100 cycles), rewrites the frequency reading returned to the master to 0 mHz, and releases when the unattributed condition clears. Each transition is logged together with the held setpoint.

### 4.4 Calibration

A fixed CUSUM allowance produces false alarms at higher noise, so the detectors are calibrated for each combination of grid size, topology and $\sigma$. Starting from the default drift (8 mHz for D1, 100 milli-per-unit for D2), the drift is multiplied by 1.25 until a clean scenario raises no alarm on any of seeds 1 to 4; the first clean value multiplied by a further 1.25 is used as a safety margin, and the default is kept if it is already clean. The clean scenario is the attack-free grid with a −0.1 pu dispatch step at tick 50. Thresholds are 7.5 times the drift for D1 and 4 times the drift for D2; the defaults satisfy the same ratios (60 and 400). At $\sigma = 10$ mHz on the six-unit complete grid, the calibrated drifts are 15.6 mHz (D1) and 195.3 milli-per-unit (D2), with thresholds of 117.2 mHz and 781.3 milli-per-unit.

### 4.5 Additional components

Two further defenders are implemented and unit-tested but do not appear in the experiments: a smoother based on the median and the median absolute deviation, and a detector that applies a CUSUM to every unit against one trusted unit.

## 5. Evaluation method

**Twin and metrics.** Every scenario is run together with an attack-free, undefended twin that has the same seed and therefore the same noise and load step. The error at each tick is the maximum over units of the absolute difference between the two runs' frequencies, in mHz. Three quantities are taken from a run of 3000 ticks (30 s): the *peak* error over the run; the *late* error, the mean over the last 300 ticks; and the *undetected* error, the maximum before the first alarm of any detector active in that mode (the whole run if none alarms). Observer mode uses only the observer's alarms, median mode only D1's, and fusion both.

**Experiment 1: error against noise.** Six units, complete graph, $\sigma \in \{0, 2, 5, 10, 20\}$ mHz, with detectors calibrated at each $\sigma$. For each tier and mode, the reported value is the worst case over that tier's parameter sweep (Table 1). The replay tier applies a −0.1 pu dispatch step to unit 1 at tick 0 in both runs of the pair; the other tiers run without a load step. Each point is a single run with seed 1.

**Experiment 2: attribution.** Attribution accuracy is the fraction of trials in which the set of flagged units equals the set of forged units exactly. In trial $t$, the forged units are the $k$ consecutive units starting at index $t \bmod n$, with a bias of 60 mHz (blind for $k = 1$, collusion for $k > 1$), seed $100 + t$, 2000 ticks, a −0.1 pu step at tick 50 and calibrated detectors. Each point uses 100 trials, so its standard error is at most 0.05. Panel (a) fixes $\sigma = 10$ mHz and $k = 1$ and varies $n$ and the topology for the observer and the median. Panel (b) fixes the complete graph and $\sigma = 2$ mHz and varies $k$ for the median.

**Statistical scope.** Experiment 1 uses one seed per point and reports no confidence intervals. The calibration seeds include seed 1, so false-alarm control in Experiment 1 is not held out. A held-out false-alarm check at $\sigma = 2, 5, 10, 20$ mHz (20 seeds each, no alarms) was run in the NumPy emulator used during design and was not repeated in the Rust evaluation.

## 6. Results

**Principal findings.**

1. Median and fusion reduce the worst undetected error of single-unit attacks from the undefended level to about 2 mHz at low noise. The observer reaches this level less often and loses sensitivity as noise rises.
2. The observer never reduces the late error, which equals the undefended value in all 25 tier–noise cases.
3. Median attribution is exact below $n/2$ forged units and zero at $n/2$ and above. Observer attribution depends on topology.
4. The fusion fail-safe reduces the late error of a three-of-six collusion from 30 mHz to between 2.0 and 11.6 mHz, at the cost of holding the setpoint and, in the replay tier, large early peaks when the fail-safe starts within the first 100 cycles.
5. Stealth damage is bounded by the detector allowance and is not removed.

### 6.1 Undetected error

![Worst undetected error against noise, one panel per attacker tier](figures/plot1_undetected.svg)

*Figure 1. Worst undetected frequency error against measurement noise for each attacker tier (six units, complete graph). The median curve is dashed and lies beneath the fusion curve wherever the two coincide.*

**Table 2.** Worst undetected error (mHz) behind Figure 1. Columns give the noise level $\sigma$ in mHz.

| tier | mode | 0 | 2 | 5 | 10 | 20 |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: |
| blind | undefended | 13.74 | 13.94 | 13.94 | 13.91 | 13.88 |
|  | observer | 2.14 | 2.14 | 2.14 | 3.74 | 6.82 |
|  | median | 1.93 | 1.99 | 1.81 | 3.69 | 6.67 |
|  | fusion | 1.93 | 1.99 | 1.81 | 3.69 | 6.67 |
| replay | undefended | 5.75 | 6.59 | 6.94 | 7.90 | 9.98 |
|  | observer | 2.06 | 1.82 | 1.70 | 6.09 | 7.86 |
|  | median | 0.92 | 0.85 | 0.59 | 1.89 | 6.14 |
|  | fusion | 0.92 | 0.85 | 0.59 | 1.89 | 5.10 |
| ramp | undefended | 10.00 | 10.28 | 10.28 | 10.49 | 10.28 |
|  | observer | 4.95 | 4.92 | 5.57 | 6.69 | 7.46 |
|  | median | 1.93 | 1.98 | 1.95 | 3.81 | 6.28 |
|  | fusion | 1.93 | 1.98 | 1.95 | 3.81 | 5.70 |
| stealth | undefended | 1.63 | 1.87 | 1.75 | 2.96 | 5.24 |
|  | observer | 1.63 | 1.74 | 1.75 | 2.85 | 4.99 |
|  | median | 1.63 | 1.87 | 1.75 | 2.85 | 5.24 |
|  | fusion | 1.63 | 1.74 | 1.75 | 2.85 | 4.99 |
| collusion | undefended | 30.00 | 30.28 | 30.28 | 30.28 | 30.00 |
|  | observer | 10.00 | 10.00 | 9.99 | 13.89 | 29.95 |
|  | median | 2.32 | 2.32 | 2.46 | 10.00 | 12.20 |
|  | fusion | 2.32 | 2.32 | 2.46 | 10.00 | 12.20 |

Without defence, the error equals the damage floor of Section 3: 13.7–13.9 mHz for blind, 10.0–10.5 mHz for ramp and 30 mHz for collusion. With defence, median and fusion bring blind to 1.8–2.0 mHz for $\sigma \le 5$ mHz and to 3.7 and 6.7 mHz at 10 and 20 mHz. Ramp falls to 1.9–3.8 mHz up to $\sigma = 10$ mHz, and replay to 0.6–1.9 mHz over the same range.

The error grows with noise because the calibrated allowance grows with it: at $\sigma = 10$ mHz the D1 drift is 15.6 mHz against a default of 8 mHz. The observer is affected more strongly. In the replay tier its undetected error is 1.7–2.1 mHz up to $\sigma = 5$ mHz and 6.1 and 7.9 mHz at 10 and 20 mHz. In the fusion replay runs of Section 6.4, the observer's alarm lags that of D1 by 5–7 cycles at $\sigma = 5$ mHz and by 25–37 cycles at 10 mHz.

Median and fusion have identical undetected errors in most cells, since the same D1 alarm bounds both. They differ where the observer layer of fusion alarms first: replay and ramp at $\sigma = 20$ mHz (5.1 against 6.1 mHz, and 5.7 against 6.3 mHz) and in the stealth tier.

**Stealth.** All modes stay between 1.6 and 3.0 mHz up to $\sigma = 10$ mHz and between 5.0 and 5.2 mHz at 20 mHz. The stealth attacker sets its bias below the calibrated allowance of the median detector, so the steady damage is bounded by that allowance (divided by $N$ for the mean), and no defender built on the same detector removes it. This is the situation studied by Urbina et al. [4] for industrial control systems. Table 3 shows which detector reacts: at $\sigma = 0$ and 2 mHz the median detector never alarms in the three settings, whereas the observer alarms in two.

**Table 3.** Stealth tier: number of the three settings (margins 1, 2 and 4 mHz) in which each mode raised an alarm. Columns give $\sigma$ in mHz.

| mode | 0 | 2 | 5 | 10 | 20 |
| :--- | ---: | ---: | ---: | ---: | ---: |
| observer | 2 | 2 | 2 | 3 | 3 |
| median | 0 | 0 | 1 | 2 | 3 |
| fusion | 2 | 2 | 2 | 3 | 3 |

### 6.2 Detection and mitigation

![Worst late error against noise, one panel per attacker tier](figures/plot1b_residual.svg)

*Figure 2. Worst late error (mean over the last 3 s) after the defence has acted. The undefended curve (dashed grey) lies exactly beneath the observer curve.*

**Table 4.** Worst late error (mHz) behind Figure 2. Columns give $\sigma$ in mHz.

| tier | mode | 0 | 2 | 5 | 10 | 20 |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: |
| blind | undefended | 13.45 | 13.30 | 13.31 | 13.47 | 13.32 |
|  | observer | 13.45 | 13.30 | 13.31 | 13.47 | 13.32 |
|  | median | 0.67 | 0.83 | 0.92 | 1.73 | 3.32 |
|  | fusion | 0.67 | 0.83 | 0.92 | 1.73 | 7.15 |
| replay | undefended | 5.24 | 5.96 | 6.52 | 7.46 | 9.09 |
|  | observer | 5.24 | 5.96 | 6.52 | 7.46 | 9.09 |
|  | median | 0.26 | 0.59 | 0.35 | 1.22 | 3.64 |
|  | fusion | 0.00 | 0.44 | 0.35 | 0.62 | 3.17 |
| ramp | undefended | 10.00 | 10.03 | 10.00 | 9.97 | 9.99 |
|  | observer | 10.00 | 10.03 | 10.00 | 9.97 | 9.99 |
|  | median | 0.00 | 0.17 | 0.23 | 2.21 | 4.04 |
|  | fusion | 0.00 | 0.17 | 0.23 | 2.21 | 4.04 |
| stealth | undefended | 1.33 | 1.05 | 1.11 | 2.56 | 5.00 |
|  | observer | 1.33 | 1.05 | 1.11 | 2.56 | 5.00 |
|  | median | 1.33 | 1.05 | 1.00 | 2.00 | 1.89 |
|  | fusion | 0.56 | 1.03 | 1.31 | 1.63 | 3.89 |
| collusion | undefended | 30.00 | 30.03 | 30.00 | 30.00 | 29.99 |
|  | observer | 30.00 | 30.03 | 30.00 | 30.00 | 29.99 |
|  | median | 30.00 | 29.79 | 29.88 | 29.82 | 29.59 |
|  | fusion | 2.00 | 2.03 | 3.31 | 11.63 | 11.15 |

Figure 2 and Table 4 give the error that remains once the defence has acted. The observer's late error equals the undefended value in all 25 tier–noise cases, as intended: it detects and does nothing else.

Median repairs single-unit attacks (late error 0.0–4.04 mHz in blind, ramp and replay) but not collusion, where its late error remains at 29.6–30.0 mHz. With three of six units forged, the median of the other five readings is itself forged for every honest unit, and attribution fails (Section 6.3). Its *undetected* error in the same tier is small (2.3 mHz at $\sigma = 0$) because it alarms at once. A detection is therefore not a mitigation, and the undetected metric alone would conceal the difference.

Fusion reduces the late error of collusion to 2.0 mHz at $\sigma = 0$ and 2 mHz, 3.3 mHz at 5, 11.6 mHz at 10 and 11.2 mHz at 20. It performs worse than median in three cases: blind at $\sigma = 20$ mHz (7.2 against 3.3 mHz), stealth at $\sigma = 5$ mHz (1.3 against 1.0 mHz) and stealth at $\sigma = 20$ mHz (3.9 against 1.9 mHz).

### 6.3 Attribution

![Attribution accuracy against grid size and against number of forged units](figures/plot2_attribution.svg)

*Figure 3. Attribution accuracy, 100 trials per point. (a) One forged unit, $\sigma = 10$ mHz, against grid size, topology and detector. (b) Median detector against the number of forged units, complete graph, $\sigma = 2$ mHz.*

**Table 5.** Panel (a): attribution accuracy with one forged unit at $\sigma = 10$ mHz, by number of units $n$. The chorded graph is undefined for $n = 4$, where it equals the complete graph.

| mode | topology | 4 | 6 | 8 | 10 | 12 |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: |
| observer | complete | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 |
|  | chorded | – | 0.39 | 0.68 | 0.52 | 0.28 |
|  | ring | 0.73 | 1.00 | 1.00 | 1.00 | 1.00 |
| median | complete | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 |
|  | chorded | – | 1.00 | 1.00 | 1.00 | 1.00 |
|  | ring | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 |

**Table 6.** Panel (b): median attribution accuracy against the number of forged units $k$ (columns), complete graph, $\sigma = 2$ mHz.

| n | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 6 | 1.00 | 1.00 | 0.00 | 0.00 | – | – | – |
| 8 | 1.00 | 1.00 | 1.00 | 0.00 | 0.00 | – | – |
| 12 | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 | 0.00 | 0.00 |

Median attribution is 1.00 while $k < n/2$ and 0.00 from $k = n/2$ upwards, for $n = 6$, 8 and 12 (Table 6). This matches the redundancy limit of the problem. All units measure the same synchronous frequency, and correcting $k$ forged readings out of $N$ without knowing which they are requires $N > 2k$. For noiseless sensors this is the sparse-observability condition of Fawzi et al. [5]; with noise, Nakahira and Mo [6] show that the analogous detectability condition is necessary for bounded error (see also [7]). The median attains this bound. A defender that relies only on the agreement among frequency readings cannot exceed it, and cannot see an attack at all when every unit is forged by the same amount. The power channel is what allows the observer to alarm under collusion (Table 2), but it repairs nothing.

Observer attribution with one forged unit is 1.00 on the complete graph for every $n$ and on the ring for $n \ge 6$ (Table 5). It is lower on the chorded graph (0.39, 0.68, 0.52 and 0.28 for $n = 6$, 8, 10 and 12) and on the four-unit ring (0.73). The six-unit chorded graph is the complete graph without its antipodal pairs, so the two units of each antipodal pair have identical neighbour sets; the same holds for opposite units of the four-cycle. Units with identical neighbour sets are hard to distinguish from the power residual, which agrees with the low values in those two cases. It does not account for the chorded results at $n = 8$, 10 and 12, and no experiment reported here isolates their cause.

### 6.4 Cost of the fail-safe

**Table 7.** Worst peak error (mHz), median against fusion. Columns give $\sigma$ in mHz.

| tier | mode | 0 | 2 | 5 | 10 | 20 |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: |
| blind | median | 1.93 | 1.99 | 1.92 | 3.69 | 6.67 |
|  | fusion | 1.93 | 1.99 | 1.92 | 3.69 | 8.63 |
| replay | median | 1.37 | 1.62 | 0.99 | 2.70 | 6.14 |
|  | fusion | 34.07 | 34.08 | 41.40 | 2.21 | 44.73 |
| ramp | median | 1.95 | 1.99 | 1.98 | 3.86 | 6.28 |
|  | fusion | 1.95 | 1.99 | 1.98 | 3.86 | 5.70 |
| stealth | median | 1.63 | 1.87 | 1.75 | 2.85 | 5.24 |
|  | fusion | 1.63 | 1.74 | 1.91 | 2.85 | 6.76 |
| collusion | median | 30.00 | 30.63 | 30.87 | 31.00 | 39.50 |
|  | fusion | 10.00 | 10.00 | 9.96 | 15.44 | 39.50 |

Table 7 gives the worst peak error. In the replay tier the peak of fusion is 34.1, 34.1, 41.4, 2.2 and 44.7 mHz at $\sigma = 0, 2, 5, 10, 20$ mHz, against 1.4, 1.6, 1.0, 2.7 and 6.1 mHz for median. Fusion also has the lower collusion peak at low noise (10.0 against 30.0 mHz at $\sigma = 0$), and the two are equal at $\sigma = 20$ mHz (39.5 mHz).

To locate the source of the replay peaks, the three replay lengths were run as separate cases at $\sigma = 5$ and 10 mHz (Table 8). Only the 40-cycle replay enters the fail-safe in either case, and at $\sigma = 5$ mHz it is the only attack with a large peak.

**Table 8.** Fusion in the replay tier, with the three replay lengths run separately. The other two attacks never enter the fail-safe.

| σ (mHz) | first fail-safe, 40-cycle replay | its peak (mHz) | peaks of the other two (mHz) | observer lag behind D1 (cycles) |
| ---: | ---: | ---: | ---: | ---: |
| 5 | cycle 79 | 41.40 | 0.92, 0.81 | 5–7 |
| 10 | cycle 156 | 2.21 | 1.96, 1.70 | 25–37 |

The fail-safe holds the oldest of the last 101 master-intended writes. At cycle 79 fewer than 101 writes exist, so the held write is the one from cycle 0, issued before the secondary response to the step at tick 0 had developed; holding it undoes that response, and the peak is 41.4 mHz. At cycle 156 the held write dates from about cycle 55. The longer observer lag at $\sigma = 10$ mHz delays the fail-safe beyond the first 100 cycles, which would explain the small peak at that noise level. The two cases agree with this account, but no controlled experiment, such as varying the rollback depth, was run to isolate it, and the cases at $\sigma = 0$, 2 and 20 mHz were not examined individually. Their peaks of 34–45 mHz are of the same size as the $\sigma = 5$ mHz case.

A fail-safe that starts within the first 100 cycles of a run, which here are also the first 100 cycles after the load step, holds a write issued before the secondary response to that step. In the two cases examined, the large peak appears only when the fail-safe starts in that window, which points to the fixed rollback depth rather than to the attack. The evidence is circumstantial, and a rollback-depth sweep would settle it. A possible remedy, not implemented, is to roll back to the last write preceding the first alarm.

### 6.5 Audit log

For a blind bias of 60 mHz on unit 3 of a six-unit complete grid at $\sigma = 2$ mHz in fusion mode, the log (`docs/figures/audit.csv`) has one row per event with the columns layer, cycle, unit, kind, a and b. Median rows give the reading (a) and the reference used (b) in mHz; power rows give the CUSUM statistic (a); fail-safe rows give the held setpoint (a). The log contains a median alarm for unit 3 at cycle 1 (reading 62 mHz, reference 0 mHz), 299 corrections (readings 54–65 mHz with a mean of 59.8; references from −4 to 3 mHz with a mean of −0.07 and a standard deviation of 1.14), and a power-layer alarm for unit 3 at cycle 4 with a statistic of 497.7 milli-per-unit. It contains no fail-safe rows, because D1 attributes the single forged unit.

## 7. Limitations

- **Transport.** The link is in memory. Sockets, latency, jitter and loss are absent, so denial-of-service, delay and timing attacks are not modelled.
- **Plant.** The network is lossless, the dynamics are phasor-level, all units have identical parameters, and only frequency readings carry noise. Most results use six units.
- **Statistics.** Experiment 1 has one seed per point and is calibrated on a seed set that includes its evaluation seed. Experiment 2 has 100 trials per point. No confidence intervals are drawn.
- **Attackers.** The forged units are fixed in Experiment 1 (unit 3, or units 1 to 3). The stealth tier is tuned to the calibrated allowance of the median detector only; no tier is tuned to the observer or the fail-safe.
- **Observer.** It requires an accurate model, and a 10 % error in the adverse direction blinds it. Its attribution was evaluated for one forged unit only.
- **Fusion.** The fail-safe trades availability for safety, and large peaks occur when it starts early in a run, probably because of its fixed rollback depth (Section 6.4).
- **Scope of comparison.** The smoother and the trusted-unit detector are implemented but not evaluated, and no numerical comparison with published detectors was attempted.

## 8. Related work

Urbina et al. [4] study how to limit the impact of stealthy attacks on industrial control systems. In microgrids, Liu et al. [8] pair detection with recursive impact mitigation against false data injection on the secondary layer, Intriago et al. [9] use residual-based detection in inverter-based microgrids, and Lu et al. [10] address intrusion detection in distributed frequency control. The present study differs in scope: a single simulator carries the complete detect, attribute, correct and log chain together with a tiered attacker, and it reports where each stage fails.

Fawzi et al. [5], Nakahira and Mo [6] and Mishra et al. [7] treat state estimation under sparse sensor attacks and give the redundancy conditions behind the majority limit of Section 6.3. Jamali et al. [3] are discussed in Section 1.

## 9. Implementation and reproducibility

The workspace comprises seven crates (`modbus`, `plant`, `nodes`, `sim`, `attacker`, `defender`, `eval`) and 220 automated tests. The scope, designs and evaluation plan were defined by the author, who also ran all experiments; AI assistants (Claude and Qwen) were used for specifications, tests, code and text. Initial thresholds were sized with NumPy emulators of the plant and the detectors, and all reported numbers come from the Rust implementation.

To reproduce the results:

```
cargo test --workspace --release
cargo run --release -p eval --bin plots -- --out out --trials 100
python3 tools/make_tables.py
```

The `plots` binary writes the CSV files, the three SVG figures and the audit log to the `--out` directory; the committed copies are in `docs/figures`. Without `--trials`, Experiment 2 uses 12 trials. The per-attack runs of Table 8 use `crates/eval/src/bin/cell.rs`. The script `tools/make_tables.py` prints the tables of this report from the committed CSV files and uses only the standard library; `tools/gen_pcap.py`, used for the Wireshark check in Section 2.2, requires the Python package scapy. The results were produced with Rust 1.97.0. The declared minimum, `rust-version = "1.88"`, is derived from the language features used (let chains) and from clippy's `incompatible_msrv` lint; it has not been compiled on that version.

## References

1. Modbus Organization, "MODBUS Application Protocol Specification V1.1b3," Apr. 2012.
2. Modbus Organization, "MODBUS Messaging on TCP/IP Implementation Guide V1.0b," Oct. 2006.
3. M. Jamali, M. S. Sadabadi and M. Davari, "A Cyber-Resilient Secondary Frequency Control Framework for Virtual-Synchronous-Generator-Controlled Microgrids With Grid-Forming Inverter-Based Resources," *IEEE Trans. Ind. Electron.*, vol. 73, no. 3, pp. 3992–4006, Mar. 2026, doi: 10.1109/TIE.2025.3607983.
4. D. I. Urbina, J. A. Giraldo, A. A. Cárdenas, N. O. Tippenhauer, J. Valente, M. Faisal, J. Ruths, R. Candell and H. Sandberg, "Limiting the Impact of Stealthy Attacks on Industrial Control Systems," in *Proc. ACM SIGSAC Conf. Computer and Communications Security (CCS)*, Vienna, Austria, 2016, pp. 1092–1105, doi: 10.1145/2976749.2978388.
5. H. Fawzi, P. Tabuada and S. Diggavi, "Secure Estimation and Control for Cyber-Physical Systems Under Adversarial Attacks," *IEEE Trans. Autom. Control*, vol. 59, no. 6, pp. 1454–1467, Jun. 2014, doi: 10.1109/TAC.2014.2303233.
6. Y. Nakahira and Y. Mo, "Attack-Resilient $\mathcal{H}_2$, $\mathcal{H}_\infty$, and $\ell_1$ State Estimator," *IEEE Trans. Autom. Control*, vol. 63, no. 12, pp. 4353–4360, Dec. 2018, doi: 10.1109/TAC.2018.2819686.
7. S. Mishra, Y. Shoukry, N. Karamchandani, S. N. Diggavi and P. Tabuada, "Secure State Estimation Against Sensor Attacks in the Presence of Noise," *IEEE Trans. Control Netw. Syst.*, vol. 4, no. 1, pp. 49–59, Mar. 2017, doi: 10.1109/TCNS.2016.2606880.
8. M. Liu, X. Zhang, R. Zhang, Z. Zhou, Z. Zhang and R. Deng, "Detection-Triggered Recursive Impact Mitigation against Secondary False Data Injection Attacks in Cyber-Physical Microgrid," *IEEE Trans. Smart Grid*, vol. 16, no. 2, pp. 1744–1761, 2025, doi: 10.1109/TSG.2024.3493754.
9. A. Intriago, F. Liberati, N. D. Hatziargyriou and C. Konstantinou, "Residual-Based Detection of Attacks in Cyber-Physical Inverter-Based Microgrids," arXiv:2306.07082, 2023.
10. L.-Y. Lu, H. J. Liu, H. Zhu and C.-C. Chu, "Intrusion Detection in Distributed Frequency Control of Isolated Microgrids," *IEEE Trans. Smart Grid*, vol. 10, no. 6, pp. 6502–6515, Nov. 2019, doi: 10.1109/TSG.2019.2906573.
