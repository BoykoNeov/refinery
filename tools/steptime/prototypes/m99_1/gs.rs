// M99.1 (docs/DESIGN.md §99): the feed drum's gas, the charge, the column's drum and the bed, a line every so often.
// args: scenario, solver, ticks, every, then "tick:command json" with $node_name for its id
use refinery_godot_ext::bridge::Session; use serde_json::Value; use std::collections::BTreeMap;
fn main(){let a:Vec<String>=std::env::args().collect();let src=std::fs::read_to_string(&a[1]).unwrap().replace("flow = \"newton\"",&format!("flow = \"{}\"",a[2]));
let ticks:i64=a[3].parse().unwrap();let every:i64=a[4].parse().unwrap();let mut p=Session::new();let r=p.load_scenario(&src);assert_eq!(r,"null","{r}");
let s:Value=serde_json::from_str(&p.snapshot_json()).unwrap();let mut names:Vec<(String,usize)>=s["nodes"].as_array().unwrap().iter().enumerate().map(|(i,n)|(n["name"].as_str().unwrap().into(),i)).collect();names.sort_by_key(|n|-(n.0.len() as i64));
let id:BTreeMap<String,usize>=names.iter().cloned().collect();
let mut st:BTreeMap<i64,Vec<String>>=BTreeMap::new();for c in &a[5..]{let (t,j)=c.split_once(':').unwrap();let mut j=j.to_string();for (n,i) in &names{j=j.replace(&format!("${n}"),&i.to_string());}st.entry(t.parse().unwrap()).or_default().push(j)}
let sup=s["edges"].as_array().unwrap().iter().any(|e|e["name"]=="blanket_inlet");
let mut low=f64::MAX;let mut hi:f64=0.0;let mut hard=0;
for t in 0..=ticks{for c in st.get(&t).into_iter().flatten(){let r=p.apply_command_json(c);println!("-- {t} {c} {}",if r=="null"{""}else{&r})}
let r=p.tick();if r!="null"{println!("STOP {t} {}",&r[..r.len().min(300)]);return}
let v:Value=serde_json::from_str(&p.snapshot_json()).unwrap();let f=|x:&Value|x.as_f64().unwrap_or(f64::NAN);
let e=|s:&str|{let i=v["edges"].as_array().unwrap().iter().position(|e|e["name"]==s);i.map_or(f64::NAN,|i|f(&v["edges"][i]["stream"]["mass_flow"]))};
let n=|s:&str|&v["nodes"][id[s]];let d=&n("feed_drum")["kind"];let pr=f(&d["blanket"])/1e5;low=low.min(pr);hi=hi.max(pr);hard=hard.max(v["solver"]["iterations"].as_i64().unwrap_or(0));
if t%every==0{println!("{t:6} P {pr:.3} L {:.3} T {:.1} N2 {:.2} in {:.4} out {:.4} | gas oil {:.2} charge {:.2} frac {:.3} divert {:.2} | col {:.3} gas {:.2} in {:.3} | bed {:.1} sep {:.1} trips {}",f(&v["controls"][3]["measurement"]["m"]),f(&d["temperature"])-273.15,f(&d["gas_space"]["mass"]),if sup{e("blanket_inlet")}else{0.0},if sup{e("blanket_vent_line")}else{0.0},e("gas_oil_to_drum"),e("charge_inlet"),f(&n("charge_pump")["pump_suction"]["head_fraction"]),e("divert_rundown"),
 f(&n("column")["column_operation"]["holdup"]["condenser"]["overhead"]["drum_pressure_pa"])/1e5,f(&n("column")["column_operation"]["holdup"]["condenser"]["make_up_gas"]["held_kg"]),e("nitrogen_inlet"),f(&n("gas_oil_bed")["kind"]["bed"]["temperature"])-273.15,f(&n("separator")["pressure_pa"])/1e5,v["trips"].as_array().unwrap().iter().filter(|t|t["state"].to_string().contains("ripped")).count());}}
println!("lowest {low:.4} highest {hi:.4}");}
