//! M90.2 — the overhead plant's key range (DESIGN §87.2), M89.3's probes
//! (`../m89_3/m89_3_probes.rs`) on `crude_unit_overhead.toml`, reading the
//! drum and the drop beside the top. PROBES, not committed as tests: kept in
//! `tools/steptime/prototypes/m90_2/`. To run, add this file to
//! `tests/suite.rs` as a module and run
//! `cargo test -p refinery-scenarios --test suite m90_2_probes:: -- --ignored --nocapture`
//! at below-normal priority. `THREADS` (default 12), `RUNS`, `MINUTES`,
//! `SEED` as M75.4's.
//!
//! Run once on 2026-12-07 (16 threads): `probe_half_feed_reboiler` ran (55-75 MW
//! clean, 80 MW and up flooding tray 12, DESIGN §87.2); `probe_new_key_corners` had
//! not finished in 53 minutes, in the slow search (C40), and was stopped at the
//! hour's cap; `probe_vacuum_restore` was stopped at 20 minutes; the walks did
//! not start (the transient ran earlier, from the stories' file, §87.2). The rest
//! is M90.3's, on the faster search. Superseded by `../m90_3/m90_3_probes.rs`:
//! the same cases in one queue, each printed as it finishes (these print only
//! at the end, so a run stopped at the hour's cap left nothing).

use refinery_core::engine::Engine;
use refinery_core::graph::{ControlMode, ControlledValue, LoopId, NodeKind};
use refinery_core::snapshot::Command;
use refinery_core::units::{Kelvin, KgPerSec, Watt};

use crate::column_empty::{engine_of, reading};

const PLANT: &str = include_str!("../../../scenarios/crude_unit_overhead.toml");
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

/// PROBE: the new keys' corners, the holding plant's keys at the file's.
#[test]
#[ignore]
fn probe_new_key_corners() {
    let mut corners = Vec::new();
    for inlet in [5.0, 65.0] {
        for flow in [0.0, 1.0] {
            for feed in [0.5, 1.0] {
                for furnace in ["auto330", "auto380", "manual0", "manual40"] {
                    for pressure_manual in [false, true] {
                        corners.push((inlet, flow, feed, furnace, pressure_manual));
                    }
                }
            }
        }
    }
    let threads = env("THREADS", 12) as usize;
    let next = std::sync::atomic::AtomicUsize::new(0);
    let lines = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let Some(&(inlet, flow, feed, furnace, pressure_manual)) = corners.get(i) else {
                    break;
                };
                let mut engine = engine_of(PLANT).unwrap();
                let column = engine.graph.find_node("column").unwrap();
                let heater = engine.graph.find_node("furnace").unwrap();
                let mut seen = Seen::new();
                let started = std::time::Instant::now();
                let mut go = || -> Result<(), String> {
                    seen.tick(&mut engine, 600, 0)?;
                    let e = |r: Result<(), refinery_core::error::SimError>| {
                        r.map_err(|e| e.to_string())
                    };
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
                lines.lock().unwrap().push(format!(
                    "water {inlet:2} °C x{flow} feed {feed:.1} furnace {furnace:8} pressure loop {}: {} [{:.0} s] — {outcome}",
                    if pressure_manual { "MANUAL" } else { "auto  " },
                    seen.line(),
                    started.elapsed().as_secs_f64()
                ));
            });
        }
    });
    let mut lines = lines.into_inner().unwrap();
    lines.sort();
    for l in &lines {
        println!("CORNER {l}");
    }
}

/// PROBE: random walks over every key, a random key a minute: a press or a
/// jump on the holding plant's keys, the new keys, the toggles.
#[test]
#[ignore]
fn probe_random_walks() {
    let runs = env("RUNS", 48);
    let minutes = env("MINUTES", 30) as u32;
    let threads = env("THREADS", 12) as usize;
    let next = std::sync::atomic::AtomicU64::new(0);
    let lines = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let seed = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if seed >= runs {
                    break;
                }
                if let Ok(only) = std::env::var("SEED") {
                    if only.parse::<u64>().unwrap() != seed {
                        continue;
                    }
                }
                let mut rng =
                    0x9E37_79B9_7F4A_7C15u64 ^ (seed.wrapping_mul(0x2545_F491_4F6C_DD1D) + 1);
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
                                    NodeKind::Furnace { duty, .. } => {
                                        (duty.value() / 1e6 / 5.0).round() * 5.0
                                    }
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
                lines.lock().unwrap().push(format!(
                    "seed {seed:2}: {} [{:.0} s] — {} | {}",
                    seen.line(),
                    started.elapsed().as_secs_f64(),
                    outcome.chars().take(300).collect::<String>(),
                    log.join(" ")
                ));
            });
        }
    });
    let mut lines = lines.into_inner().unwrap();
    lines.sort();
    for l in &lines {
        println!("WALK {l}");
    }
}

/// PROBE: the two refused corners' neighbours — the pressure loop MANUAL,
/// half feed, furnace by hand at 0 MW, the water's inlet swept; then which
/// half of the restore the column refuses: the water alone, AUTO alone, both.
#[test]
#[ignore]
fn probe_vacuum_restore() {
    let mut cases = Vec::new();
    for inlet in [5.0, 10.0, 15.0, 20.0, 25.0] {
        for restore in ["water", "auto", "both"] {
            cases.push((inlet, restore));
        }
    }
    let threads = env("THREADS", 12) as usize;
    let next = std::sync::atomic::AtomicUsize::new(0);
    let lines = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let Some(&(inlet, restore)) = cases.get(i) else {
                    break;
                };
                let mut engine = engine_of(PLANT).unwrap();
                let column = engine.graph.find_node("column").unwrap();
                let heater = engine.graph.find_node("furnace").unwrap();
                let mut seen = Seen::new();
                let mut at_restore = 0.0;
                let mut go = || -> Result<(), String> {
                    let e = |r: Result<(), refinery_core::error::SimError>| {
                        r.map_err(|e| e.to_string())
                    };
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
                lines.lock().unwrap().push(format!(
                    "water {inlet:2} °C restore {restore:5}: the drum at restore {:.3} bar, {} — {outcome}",
                    at_restore / 1e5,
                    seen.line()
                ));
            });
        }
    });
    let mut lines = lines.into_inner().unwrap();
    lines.sort();
    for l in &lines {
        println!("VACUUM {l}");
    }
}

/// PROBE: the feed halved with the reboiler at each duty — which trays flood
/// or weep over the last 3 000 ticks of 9 000 (an operator's turndown).
#[test]
#[ignore]
fn probe_half_feed_reboiler() {
    let duties = [55.0, 60.0, 62.5, 65.0, 67.5, 70.0, 72.5, 75.0, 80.0, 86.68];
    let lines: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = duties
            .iter()
            .map(|&mw| {
                scope.spawn(move || {
                    let mut engine = engine_of(PLANT).unwrap();
                    let column = engine.graph.find_node("column").unwrap();
                    let mut flooded = std::collections::BTreeSet::new();
                    let mut wept = std::collections::BTreeSet::new();
                    let run = (|| -> Result<(), String> {
                        for _ in 0..600 {
                            engine.tick().map_err(|e| e.to_string())?;
                        }
                        engine
                            .apply(Command::SetSetpoint {
                                loop_id: LoopId(1),
                                value: ControlledValue::Flow {
                                    kg_per_s: KgPerSec(0.5 * CHARGE),
                                },
                            })
                            .map_err(|e| e.to_string())?;
                        engine
                            .apply(Command::SetReboilerDuty {
                                node: column,
                                duty: Some(Watt(mw * 1e6)),
                            })
                            .map_err(|e| e.to_string())?;
                        for t in 0..9000 {
                            engine.tick().map_err(|e| e.to_string())?;
                            if t >= 6000 && t % 60 == 0 {
                                let s = engine.snapshot();
                                let op = s
                                    .nodes
                                    .iter()
                                    .find(|n| n.name == "column")
                                    .unwrap()
                                    .column_operation
                                    .clone()
                                    .unwrap();
                                flooded.extend(op.trays_flooding.iter().copied());
                                wept.extend(op.trays_weeping.iter().copied());
                            }
                        }
                        Ok(())
                    })();
                    format!(
                        "HALF reboiler {mw:6.2} MW: flooding {flooded:?} weeping {wept:?}{}",
                        run.err().map(|e| format!(" REFUSED {e}")).unwrap_or_default()
                    )
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for l in lines {
        println!("{l}");
    }
}

/// PROBE: the feed halved and the reboiler to 72.5 MW, from rest or after the
/// screen timeline's water faults (10 and 15 K warmer, back, the water lost
/// two minutes and restored); which ticks a tray floods in the next ten
/// minutes, and the top, the drum and the worst tray's flood share every 30 s.
#[test]
#[ignore]
fn probe_turndown_transient() {
    let lines: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = [false, true]
            .into_iter()
            .map(|history| {
                scope.spawn(move || {
                    let mut engine = engine_of(PLANT).unwrap();
                    let node = engine.graph.find_node("column").unwrap();
                    let mut go = |n: u32, engine: &mut Engine| {
                        for _ in 0..n {
                            engine.tick().unwrap();
                        }
                    };
                    let inlet = |e: &mut Engine, k: f64| {
                        e.apply(Command::SetCoolingWaterInlet {
                            node,
                            temperature: Kelvin(k),
                        })
                        .unwrap()
                    };
                    if history {
                        go(600, &mut engine);
                        inlet(&mut engine, 318.15);
                        go(2400, &mut engine);
                        inlet(&mut engine, 323.15);
                        go(2400, &mut engine);
                        inlet(&mut engine, 308.15);
                        go(1800, &mut engine);
                        engine
                            .apply(Command::SetCoolingWaterFlow {
                                node,
                                flow: KgPerSec(0.0),
                            })
                            .unwrap();
                        go(1200, &mut engine);
                        engine
                            .apply(Command::SetCoolingWaterFlow {
                                node,
                                flow: KgPerSec(WATER),
                            })
                            .unwrap();
                        go(2400, &mut engine);
                    } else {
                        go(10800, &mut engine);
                    }
                    engine
                        .apply(Command::SetSetpoint {
                            loop_id: LoopId(1),
                            value: ControlledValue::Flow {
                                kg_per_s: KgPerSec(0.5 * CHARGE),
                            },
                        })
                        .unwrap();
                    engine
                        .apply(Command::SetReboilerDuty {
                            node,
                            duty: Some(Watt(72.5e6)),
                        })
                        .unwrap();
                    let mut out = Vec::new();
                    let mut flooding: (Option<u32>, Option<u32>) = (None, None);
                    for tick in 1..=6000u32 {
                        engine.tick().unwrap();
                        let s = engine.snapshot();
                        let op = s
                            .nodes
                            .iter()
                            .find(|n| n.name == "column")
                            .unwrap()
                            .column_operation
                            .clone()
                            .unwrap();
                        if !op.trays_flooding.is_empty() {
                            flooding.0.get_or_insert(tick);
                            flooding.1 = Some(tick);
                        }
                        if tick % 300 == 0 {
                            let c = reading(&s).condenser.unwrap();
                            let worst = op.trays.iter().map(|t| t.flood_fraction).fold(0.0, f64::max);
                            out.push(format!(
                                "  {tick}: top {:.4} drum {:.4} bar, flooding {:?}, worst {worst:.3}",
                                c.pressure_pa / 1e5,
                                c.overhead.unwrap().drum_pressure_pa / 1e5,
                                op.trays_flooding
                            ));
                        }
                    }
                    format!(
                        "TRANSIENT after the faults {history}: flooding ticks {flooding:?}\n{}",
                        out.join("\n")
                    )
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for l in lines {
        println!("{l}");
    }
}
