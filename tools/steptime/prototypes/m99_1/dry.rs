// M99.1 (docs/DESIGN.md §99): the drum run dry from many levels with the charge valve wide; how many stop.
// args: scenario, solver, how many levels
use refinery_godot_ext::bridge::Session;
fn main(){let a:Vec<String>=std::env::args().collect();let src=std::fs::read_to_string(&a[1]).unwrap().replace("flow = \"newton\"",&format!("flow = \"{}\"",a[2]));let n:usize=a[3].parse().unwrap();let mut bad=0;
for i in 0..n{let l=0.04+0.012*i as f64/n as f64;let s2=src.replace("initial_level_m = 2.5\n",&format!("initial_level_m = {l:.6}\n"));assert!(s2!=src);
let mut p=Session::new();let r=p.load_scenario(&s2);assert_eq!(r,"null","{r}");
let v=p.node_id("charge_valve");
for c in [r#"{"cmd":"set_controller_mode","loop_id":4,"mode":"manual"}"#.to_string(),format!(r#"{{"cmd":"set_valve_opening","node":{v},"opening":0.9}}"#)]{assert_eq!(p.apply_command_json(&c),"null");}
for t in 0..60{let r=p.tick();if r!="null"{bad+=1;println!("{l:.5} t{t} {}",&r[40..r.len().min(230)]);break}}}
println!("{} {}: {bad} of {n} stop",a[1],a[2]);}
