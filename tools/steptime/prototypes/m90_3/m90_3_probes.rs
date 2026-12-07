//! M90.3 — the overhead plant's key range (DESIGN §87.2, §87.3): M90.2's probes
//! (`../m90_2/m90_2_probes.rs`, M89.3's on `crude_unit_overhead.toml`) on the
//! faster pressure search, run as ONE queue: the vacuum restore (15 cases),
//! the corners (64), the random walks (48), in that order on `THREADS`
//! threads (default 16). Each case PRINTS AS IT ENDS (M90.2's printed only at
//! the end, so a run stopped at the hour left nothing), and no case starts
//! after `CAP_MINUTES` (default 45), so the batch stays inside the hour. To
//! run, add this file to `crates/scenarios/tests/suite.rs` as a module and run
//! `cargo test -p refinery-scenarios --test suite m90_3_probes:: -- --ignored --nocapture`
//! at below-normal priority. `ONLY` = vacuum | corners | walks (or a list, `corners,vacuum`) limits the
//! queue; `RUNS`, `MINUTES` as M75.4's walks; `SEEDS` (e.g. `8,36,37`) runs those walks only.
//!
//! RUN (2026-12-07, DESIGN §87.4): 16 threads, 51.1 minutes; 115 cases ran,
//! the cap skipping walks 36–47 (run again with `SEEDS`, 5.9 minutes). 64 of
//! 64 corners, 15 of 15 vacuum restores, 47 of 48 walks: seed 8 refused at
//! tick 8 540 (the drum's settle, C43, fixed; then ran its 30 minutes).
//! RUN AGAIN on the fixed engine (2026-12-07), all 127 in two batches
//! (`ONLY=walks`, 18.9 minutes; `ONLY=vacuum,corners`, 19.6), with a
//! temporary count of the settles the fix took: only seed 8's (one); the
//! other 126 cases printed the same line as before, to the digit.

use refinery_core::engine::Engine;
use refinery_core::graph::{ControlMode, ControlledValue, LoopId, NodeKind};
use refinery_core::snapshot::Command;
use refinery_core::units::{Kelvin, KgPerSec, Watt};

use crate::column_empty::{engine_of, reading};

const PLANT: &str = include_str!("../../../../scenarios/crude_unit_overhead.toml");
const CHARGE: f64 = 103.5692;
const WATER: f64 = 1000.0;

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

/// What a run read: the top's peak and low [Pa], the drum's low and the
/// drop's most [Pa], ticks at the ceiling, the relief's most [kg/s], the
/// coil's hottest [K], whether the tubes burst.
#[derive(Default)]
struct Seen {
    peak: f64,
    low: f64,
    drum_low: f64,
    drop: f64,
    ceiling: u32,
    vent: f64,
    coil: f64,
    burst: bool,
}

impl Seen {
    fn new() -> Self {
        Self {
            low: f64::MAX,
            drum_low: f64::MAX,
            ..Self::default()
        }
    }

    fn tick(&mut self, engine: &mut Engine, n: u32, t0: u32) -> Result<(), String> {
        let furnace = engine.graph.find_node("furnace").unwrap();
        for t in 0..n {
            engine.tick().map_err(|e| format!("tick {}: {e}", t0 + t))?;
            let s = engine.snapshot();
            if let Some(c) = reading(&s).condenser {
                self.peak = self.peak.max(c.pressure_pa);
                self.low = self.low.min(c.pressure_pa);
                self.ceiling += c.at_ceiling as u32;
                if let Some(o) = &c.overhead {
                    self.drum_low = self.drum_low.min(o.drum_pressure_pa);
                    self.drop = self.drop.max(o.drop_pa);
                }
            }
            let column = s.nodes.iter().find(|n| n.name == "column").unwrap();
            let v = column
                .column_operation
                .as_ref()
                .and_then(|o| o.relief.as_ref())
                .map_or(0.0, |r| r.flow_kg_s);
            self.vent = self.vent.max(v);
            if let NodeKind::Furnace { coil, .. } = &engine.graph.node(furnace).kind {
                self.coil = self.coil.max(coil.temperature.value());
            }
            let fire = s
                .nodes
                .iter()
                .find(|n| n.name == "furnace")
                .and_then(|n| n.tube_fire_w)
                .unwrap_or(0.0);
            self.burst |= fire > 0.0;
        }
        Ok(())
    }

    fn line(&self) -> String {
        format!(
            "top {:.3}..{:.3} bar, drum low {:.3} bar, drop at most {:.3} bar, ceiling {:5} ticks, vent {:5.1} kg/s, coil {:5.1} °C{}",
            self.low / 1e5,
            self.peak / 1e5,
            self.drum_low / 1e5,
            self.drop / 1e5,
            self.ceiling,
            self.vent,
            self.coil - 273.15,
            if self.burst { " TUBES BURST" } else { "" }
        )
    }
}

fn mode(engine: &mut Engine, id: u32, manual: bool) -> Result<(), String> {
    engine
        .apply(Command::SetControllerMode {
            loop_id: LoopId(id),
            mode: if manual {
                ControlMode::Manual
            } else {
                ControlMode::Auto
            },
        })
        .map_err(|e| e.to_string())
}

/// One corner: the new keys' corners, the holding plant's keys at the file's.
fn corner(inlet: f64, flow: f64, feed: f64, furnace: &str, pressure_manual: bool) -> String {
    let mut engine = engine_of(PLANT).unwrap();
    let column = engine.graph.find_node("column").unwrap();
    let heater = engine.graph.find_node("furnace").unwrap();
    let mut seen = Seen::new();
    let started = std::time::Instant::now();
    let mut go = || -> Result<(), String> {
        seen.tick(&mut engine, 600, 0)?;
        let e = |r: Result<(), refinery_core::error::SimError>| r.map_err(|e| e.to_string());
        if pressure_manual {
            mode(&mut engine, 0, true)?;
        }
        e(engine.apply(Command::SetCoolingWaterInlet {
            node: column,
            temperature: Kelvin(inlet + 273.15),
        }))?;
        e(engine.apply(Command::SetCoolingWaterFlow {
            node: column,
            flow: KgPerSec(flow * WATER),
        }))?;
        e(engine.apply(Command::SetSetpoint {
            loop_id: LoopId(1),
            value: ControlledValue::Flow {
                kg_per_s: KgPerSec(feed * CHARGE),
            },
        }))?;
        match furnace {
            "auto330" | "auto380" => {
                let c: f64 = furnace[4..].parse().unwrap();
                e(engine.apply(Command::SetSetpoint {
                    loop_id: LoopId(2),
                    value: ControlledValue::Temperature {
                        k: Kelvin(c + 273.15),
                    },
                }))?;
            }
            _ => {
                let mw: f64 = furnace[6..].parse().unwrap();
                mode(&mut engine, 2, true)?;
                e(engine.apply(Command::SetFurnaceDuty {
                    node: heater,
                    duty: Watt(mw * 1e6),
                }))?;
            }
        }
        seen.tick(&mut engine, 12000, 600)?;
        // Undone: the water back, the loops back in AUTO.
        e(engine.apply(Command::SetCoolingWaterInlet {
            node: column,
            temperature: Kelvin(308.15),
        }))?;
        e(engine.apply(Command::SetCoolingWaterFlow {
            node: column,
            flow: KgPerSec(WATER),
        }))?;
        mode(&mut engine, 0, false)?;
        mode(&mut engine, 2, false)?;
        seen.tick(&mut engine, 3000, 12600)?;
        Ok(())
    };
    let outcome = match go() {
        Ok(()) => "ran".to_string(),
        Err(e) => format!("REFUSED {}", e.chars().take(300).collect::<String>()),
    };
    format!(
                    "water {inlet:2} °C x{flow} feed {feed:.1} furnace {furnace:8} pressure loop {}: {} [{:.0} s] — {outcome}",
                    if pressure_manual { "MANUAL" } else { "auto  " },
                    seen.line(),
                    started.elapsed().as_secs_f64()
    )
}

/// One random walk over every key, a random key a minute: a press or a jump
/// on the holding plant's keys, the new keys, the toggles.
fn walk(seed: u64, minutes: u32) -> String {
    let mut rng = 0x9E37_79B9_7F4A_7C15u64 ^ (seed.wrapping_mul(0x2545_F491_4F6C_DD1D) + 1);
    let mut rand = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let pick = |r: u64, lo: f64, hi: f64, step: f64| {
        let n = ((hi - lo) / step).round() as u64 + 1;
        lo + step * (r % n) as f64
    };
    let mut engine = engine_of(PLANT).unwrap();
    let column = engine.graph.find_node("column").unwrap();
    let heater = engine.graph.find_node("furnace").unwrap();
    let (mut outlet, mut firing, mut reflux, mut reboiler, mut flow, mut ret) =
        (355.0, 20.0, 4.0, Some(86.68), 1.0, 0.0);
    let (mut inlet, mut water, mut feed) = (35.0, 1.0, 1.0);
    let (mut cooling_on, mut total, mut drain_open) = (true, false, true);
    let (mut pressure_manual, mut furnace_manual) = (false, false);
    let mut seen = Seen::new();
    let mut log = Vec::new();
    let mut outcome = "ran".to_string();
    let started = std::time::Instant::now();
    'run: {
        if let Err(e) = seen.tick(&mut engine, 600, 0) {
            outcome = format!("REFUSED {e}");
            break 'run;
        }
        for minute in 0..minutes {
            let r = rand();
            let jump = r % 3 == 0;
            let sign = if (r >> 3) % 2 == 0 { 1.0 } else { -1.0 };
            let r = r >> 8;
            let cmds: Vec<Command> = match r % 15 {
                0 if furnace_manual => {
                    firing = if jump {
                        pick(r >> 4, 0.0, 40.0, 5.0)
                    } else {
                        (firing + 5.0 * sign).clamp(0.0, 40.0)
                    };
                    log.push(format!("F{firing}"));
                    vec![Command::SetFurnaceDuty {
                        node: heater,
                        duty: Watt(firing * 1e6),
                    }]
                }
                0 => {
                    outlet = if jump {
                        pick(r >> 4, 330.0, 380.0, 5.0)
                    } else {
                        (outlet + 5.0 * sign).clamp(330.0, 380.0)
                    };
                    log.push(format!("O{outlet}"));
                    vec![Command::SetSetpoint {
                        loop_id: LoopId(2),
                        value: ControlledValue::Temperature {
                            k: Kelvin(outlet + 273.15),
                        },
                    }]
                }
                1 => {
                    reflux = if jump {
                        pick(r >> 4, 0.5, 15.0, 0.5)
                    } else {
                        (reflux + 0.5 * sign).clamp(0.5, 15.0)
                    };
                    log.push(format!("R{reflux}"));
                    vec![Command::SetRefluxRatio {
                        node: column,
                        reflux_ratio: reflux,
                    }]
                }
                2 => {
                    reboiler = if (r >> 4) % 4 == 0 {
                        None
                    } else if jump || reboiler.is_none() {
                        Some(pick(r >> 6, 0.0, 215.0, 2.5))
                    } else {
                        Some((reboiler.unwrap() + 2.5 * sign).clamp(0.0, 215.0))
                    };
                    log.push(format!("B{reboiler:?}"));
                    vec![Command::SetReboilerDuty {
                        node: column,
                        duty: reboiler.map(|m| Watt(m * 1e6)),
                    }]
                }
                3 => {
                    flow = if jump {
                        pick(r >> 4, 0.0, 2.0, 0.25)
                    } else {
                        (flow + 0.25 * sign).clamp(0.0, 2.0)
                    };
                    log.push(format!("L{flow}"));
                    [85.0, 95.0, 65.0]
                        .into_iter()
                        .enumerate()
                        .map(|(i, f)| Command::SetLoopFlow {
                            node: column,
                            pumparound_loop: i as u32,
                            flow: KgPerSec(f * flow),
                        })
                        .collect()
                }
                4 => {
                    ret = if jump {
                        pick(r >> 4, -60.0, 60.0, 20.0)
                    } else {
                        (ret + 20.0 * sign).clamp(-60.0, 60.0)
                    };
                    log.push(format!("T{ret:+}"));
                    [150.0, 215.0, 270.0]
                        .into_iter()
                        .enumerate()
                        .map(|(i, c)| Command::SetLoopReturnTemperature {
                            node: column,
                            pumparound_loop: i as u32,
                            temperature: Kelvin(c + 273.15 + ret),
                        })
                        .collect()
                }
                5 => {
                    cooling_on = !cooling_on;
                    log.push(format!("C{}", cooling_on as u8));
                    vec![Command::SetCondenserCooling {
                        node: column,
                        on: cooling_on,
                    }]
                }
                6 => {
                    total = !total;
                    log.push(format!("X{}", total as u8));
                    vec![Command::SetTotalReflux {
                        node: column,
                        on: total,
                    }]
                }
                7 => {
                    drain_open = !drain_open;
                    log.push(format!("V{}", drain_open as u8));
                    vec![Command::SetSlopDrain {
                        node: column,
                        open: drain_open,
                    }]
                }
                8 | 9 => {
                    inlet = if jump {
                        pick(r >> 4, 5.0, 65.0, 5.0)
                    } else {
                        (inlet + 5.0 * sign).clamp(5.0, 65.0)
                    };
                    log.push(format!("W{inlet}"));
                    vec![Command::SetCoolingWaterInlet {
                        node: column,
                        temperature: Kelvin(inlet + 273.15),
                    }]
                }
                10 => {
                    water = if jump {
                        pick(r >> 4, 0.0, 1.0, 0.25)
                    } else {
                        (water + 0.25 * sign).clamp(0.0, 1.0)
                    };
                    log.push(format!("Q{water}"));
                    vec![Command::SetCoolingWaterFlow {
                        node: column,
                        flow: KgPerSec(water * WATER),
                    }]
                }
                11 | 12 => {
                    feed = if jump {
                        pick(r >> 4, 0.5, 1.0, 0.1)
                    } else {
                        (feed + 0.1 * sign).clamp(0.5, 1.0)
                    };
                    log.push(format!("A{feed:.1}"));
                    vec![Command::SetSetpoint {
                        loop_id: LoopId(1),
                        value: ControlledValue::Flow {
                            kg_per_s: KgPerSec(feed * CHARGE),
                        },
                    }]
                }
                13 => {
                    pressure_manual = !pressure_manual;
                    log.push(format!("M{}", pressure_manual as u8));
                    vec![Command::SetControllerMode {
                        loop_id: LoopId(0),
                        mode: if pressure_manual {
                            ControlMode::Manual
                        } else {
                            ControlMode::Auto
                        },
                    }]
                }
                _ => {
                    furnace_manual = !furnace_manual;
                    // MANUAL holds the firing the loop left; the
                    // walk's furnace key moves it from there.
                    firing = match &engine.graph.node(heater).kind {
                        NodeKind::Furnace { duty, .. } => (duty.value() / 1e6 / 5.0).round() * 5.0,
                        _ => 20.0,
                    };
                    log.push(format!("H{}", furnace_manual as u8));
                    vec![Command::SetControllerMode {
                        loop_id: LoopId(2),
                        mode: if furnace_manual {
                            ControlMode::Manual
                        } else {
                            ControlMode::Auto
                        },
                    }]
                }
            };
            for cmd in cmds {
                if let Err(e) = engine.apply(cmd) {
                    outcome = format!("CMD {e}");
                    break 'run;
                }
            }
            if let Err(e) = seen.tick(&mut engine, 600, 600 + minute * 600) {
                outcome = format!("REFUSED {e}");
                break 'run;
            }
        }
    }
    format!(
        "seed {seed:2}: {} [{:.0} s] — {} | {}",
        seen.line(),
        started.elapsed().as_secs_f64(),
        outcome.chars().take(4000).collect::<String>(),
        log.join(" ")
    )
}

/// One vacuum case: the pressure loop MANUAL, half feed, furnace by hand at
/// 0 MW, the water's inlet as given; restored by the water alone, AUTO alone,
/// or both.
fn vacuum(inlet: f64, restore: &str) -> String {
    let mut engine = engine_of(PLANT).unwrap();
    let column = engine.graph.find_node("column").unwrap();
    let heater = engine.graph.find_node("furnace").unwrap();
    let mut seen = Seen::new();
    let mut at_restore = 0.0;
    let mut go = || -> Result<(), String> {
        let e = |r: Result<(), refinery_core::error::SimError>| r.map_err(|e| e.to_string());
        seen.tick(&mut engine, 600, 0)?;
        mode(&mut engine, 0, true)?;
        mode(&mut engine, 2, true)?;
        e(engine.apply(Command::SetFurnaceDuty {
            node: heater,
            duty: Watt(0.0),
        }))?;
        e(engine.apply(Command::SetCoolingWaterInlet {
            node: column,
            temperature: Kelvin(inlet + 273.15),
        }))?;
        e(engine.apply(Command::SetSetpoint {
            loop_id: LoopId(1),
            value: ControlledValue::Flow {
                kg_per_s: KgPerSec(0.5 * CHARGE),
            },
        }))?;
        seen.tick(&mut engine, 12000, 600)?;
        at_restore = reading(&engine.snapshot())
            .condenser
            .and_then(|c| c.overhead)
            .map_or(0.0, |o| o.drum_pressure_pa);
        if restore != "auto" {
            e(engine.apply(Command::SetCoolingWaterInlet {
                node: column,
                temperature: Kelvin(308.15),
            }))?;
        }
        if restore != "water" {
            mode(&mut engine, 0, false)?;
        }
        seen.tick(&mut engine, 3000, 12600)?;
        Ok(())
    };
    let outcome = match go() {
        Ok(()) => "ran".to_string(),
        Err(e) => format!("REFUSED {}", e.chars().take(120).collect::<String>()),
    };
    format!(
        "water {inlet:2} °C restore {restore:5}: the drum at restore {:.3} bar, {} — {outcome}",
        at_restore / 1e5,
        seen.line()
    )
}

enum Case {
    Vacuum(f64, &'static str),
    Corner(f64, f64, f64, &'static str, bool),
    Walk(u64),
}

/// PROBE: the plant's key range, one queue, each case printed as it ends.
#[test]
#[ignore]
fn probe_key_range() {
    let only = std::env::var("ONLY").unwrap_or_default();
    let mut cases = Vec::new();
    if only.is_empty() || only.split(',').any(|o| o == "vacuum") {
        for inlet in [5.0, 10.0, 15.0, 20.0, 25.0] {
            for restore in ["water", "auto", "both"] {
                cases.push(Case::Vacuum(inlet, restore));
            }
        }
    }
    if only.is_empty() || only.split(',').any(|o| o == "corners") {
        for inlet in [5.0, 65.0] {
            for flow in [0.0, 1.0] {
                for feed in [0.5, 1.0] {
                    for furnace in ["auto330", "auto380", "manual0", "manual40"] {
                        for pressure_manual in [false, true] {
                            cases.push(Case::Corner(inlet, flow, feed, furnace, pressure_manual));
                        }
                    }
                }
            }
        }
    }
    if only.is_empty() || only.split(',').any(|o| o == "walks") {
        match std::env::var("SEEDS") {
            Ok(list) => {
                for seed in list.split(',') {
                    cases.push(Case::Walk(seed.trim().parse().unwrap()));
                }
            }
            Err(_) => {
                for seed in 0..env("RUNS", 48) {
                    cases.push(Case::Walk(seed));
                }
            }
        }
    }
    let minutes = env("MINUTES", 30) as u32;
    let threads = env("THREADS", 16) as usize;
    let cap = std::time::Duration::from_secs(env("CAP_MINUTES", 45) * 60);
    let begun = std::time::Instant::now();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let total = cases.len();
    println!(
        "KEYRANGE {total} cases on {threads} threads, none started after {} min",
        cap.as_secs() / 60
    );
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let Some(case) = cases.get(i) else {
                    break;
                };
                let at = begun.elapsed();
                if at > cap {
                    println!("SKIPPED case {i} (the cap reached)");
                    continue;
                }
                let line = match *case {
                    Case::Vacuum(inlet, restore) => format!("VACUUM {}", vacuum(inlet, restore)),
                    Case::Corner(inlet, flow, feed, furnace, manual) => {
                        format!("CORNER {}", corner(inlet, flow, feed, furnace, manual))
                    }
                    Case::Walk(seed) => format!("WALK {}", walk(seed, minutes)),
                };
                use std::io::Write;
                let mut out = std::io::stdout().lock();
                let _ = writeln!(
                    out,
                    "[{:5.1} min] {line}",
                    begun.elapsed().as_secs_f64() / 60.0
                );
                let _ = out.flush();
            });
        }
    });
    println!(
        "KEYRANGE done in {:.1} min",
        begun.elapsed().as_secs_f64() / 60.0
    );
}
