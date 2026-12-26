// probe FILE SOLVER TICKS EVERY [tick:cmd:name[:value]]...
use refinery_core::graph::*;use refinery_core::snapshot::*;use refinery_core::units::*;
fn main(){let a:Vec<String>=std::env::args().collect();
 let mut src=std::fs::read_to_string(&a[1]).unwrap();
 src=src.replace("flow = \"newton\"",&format!("flow = \"{}\"",a[2]));
 let f=refinery_scenarios::load_str(&src).unwrap();let mut e=refinery_scenarios::build_engine(&f).unwrap();
 let n:u64=a[3].parse().unwrap();let every:u64=a[4].parse().unwrap();
 let mut cmds:Vec<(u64,Vec<String>)>=a[5..].iter().map(|c|{let v:Vec<String>=c.split(':').map(|s|s.to_string()).collect();(v[0].parse().unwrap(),v[1..].to_vec())}).collect();
 cmds.sort_by_key(|c|c.0);
 let t0=std::time::Instant::now();let(mut pk,mut mn)=(f64::MIN,f64::MAX);let mut trips:Vec<String>=vec![];let mut slow=(0.0,0);
 for t in 0..n{
  for(at,c)in &cmds{if *at==t{let s=e.snapshot();let lid=|x:&str|s.controls.iter().find(|c|c.name==x).unwrap().id;let nid=|e:&refinery_core::Engine,x:&str|e.graph.find_node(x).unwrap();
   let v=||c[2].parse::<f64>().unwrap();
   let cmd=match c[0].as_str(){
    "setT"=>Command::SetSetpoint{loop_id:lid(&c[1]),value:ControlledValue::Temperature{k:Kelvin(v()+273.15)}},
    "setF"=>Command::SetSetpoint{loop_id:lid(&c[1]),value:ControlledValue::Flow{kg_per_s:KgPerSec(v())}},
    "setP"=>Command::SetSetpoint{loop_id:lid(&c[1]),value:ControlledValue::Pressure{pa:Pascal(v()*1e5)}},
    "man"=>Command::SetControllerMode{loop_id:lid(&c[1]),mode:ControlMode::Manual},
    "auto"=>Command::SetControllerMode{loop_id:lid(&c[1]),mode:ControlMode::Auto},
    "valve"=>Command::SetValveOpening{node:nid(&e,&c[1]),opening:v()},
    "duty"=>Command::SetFurnaceDuty{node:nid(&e,&c[1]),duty:Watt(v()*1e6)},
    "pump"=>Command::SetPumpOn{node:nid(&e,&c[1]),on:v()>0.5},
    "comp"=>Command::SetCompressorOn{node:nid(&e,&c[1]),on:v()>0.5},
    "water"=>Command::SetCondenserCooling{node:nid(&e,&c[1]),on:v()>0.5},
    "cw"=>Command::SetCoolingWaterFlow{node:nid(&e,&c[1]),flow:KgPerSec(v())},
    x=>panic!("{x}")};
   if let Err(x)=e.apply(cmd){println!("tick {t} REFUSED {c:?}: {x}");}}}
  let q=std::time::Instant::now();
  if let Err(x)=e.tick(){println!("tick {t} STOPPED: {x}");break;}
  let q=q.elapsed().as_secs_f64();if q>slow.0{slow=(q,t);}
  let s=e.snapshot();let node=|x:&str|s.nodes.iter().find(|n|n.name==x).unwrap();
  let b=node("gas_oil_bed").temperature_k-273.15;pk=pk.max(b);mn=mn.min(b);
  for tr in &s.trips{if let TripState::Tripped{..}=tr.state{if !trips.contains(&tr.name){trips.push(tr.name.clone());println!("tick {} TRIP {} bed {b:.2}",s.tick,tr.name);}}}
  if s.tick%every==0{
   let ed=|x:&str|&s.edges.iter().find(|n|n.name==x).unwrap().stream;let fl=|x:&str|ed(x).mass_flow.value();let tc=|x:&str|ed(x).temperature.value()-273.15;let y=|x:&str|ed(x).composition.fractions().to_vec();
   let bedk=match &node("gas_oil_bed").kind{NodeKind::BedReactor{bed,..}=>bed.temperature.value()-273.15,_=>0.0};
   let drum=match &node("feed_drum").kind{NodeKind::Tank(t)=>t.mass.value()/t.composition.fractions().iter().zip([680.,750.,800.,850.,900.,980.,550.,1e9]).map(|(w,r)|w/r).sum::<f64>()/0.0+t.mass.value(),_=>0.0};let _=drum;
   let dm=match &node("feed_drum").kind{NodeKind::Tank(t)=>(t.mass.value()*t.composition.fractions().iter().zip([680.,750.,800.,850.,900.,980.,550.,1e9]).map(|(w,r)|w/r).sum::<f64>()/t.area.value(),t.temperature.value()-273.15),_=>(0.,0.)};
   let duty=match &node("feed_furnace").kind{NodeKind::Furnace{duty,coil,..}=>(duty.value()/1e6,coil.temperature.value()-273.15),_=>(0.,0.)};
   let(yi,yo)=(y("charge_inlet"),y("reactor_outlet"));let go=fl("charge_inlet")*yi[4];
   let dr=y("gas_oil_draw");
   println!("{:6.1}m draw {:5.2}@{:6.2} go{:.3} res{:.3} col {:.3} psv {:5.1}| drum {:5.3}m {:6.2} chg {:6.3} div {:5.2}| gas {:5.3} mix {:6.1} fur {:7.3} {:5.2}MW coil {:5.1} bed {:8.3} rt {:4.0}| sep {:6.2} {:5.2}C L{:5.3} mk {:5.3} H2w {:.4} crk {:4.1} prod {:6.3} vent {:.2}",s.sim_time.value()/60.0,fl("gas_oil_draw"),tc("gas_oil_draw"),dr[4],dr[5],node("column").pressure_pa/1e5,fl("flare_header"),dm.0,dm.1,fl("charge_inlet"),fl("divert_line"),fl("recycle_line"),node("mix").temperature_k-273.15,tc("reactor_inlet"),duty.0,duty.1,bedk,node("gas_oil_bed").residence_time_s.unwrap_or(0.),node("separator").pressure_pa/1e5,node("separator").temperature_k-273.15,node("separator").separator_level_m.unwrap_or(0.),fl("makeup_inlet"),y("gas_line")[7],if go>0.0{100.*(1.-fl("reactor_outlet")*yo[4]/go)}else{0.},fl("liquid_line"),fl("flare_line"));
  }}
 println!("bed {mn:.2}..{pk:.2}; {:.1}s wall, slowest {:.2}s at {}",t0.elapsed().as_secs_f64(),slow.0,slow.1);
 if std::env::var("HEAT").is_ok(){let s=e.snapshot();for p in ["furnace_inlet","reactor_inlet__downstream","reactor_outlet"]{let x=&s.edges.iter().find(|n|n.name==p).unwrap().stream;println!("HEAT {p} {:?}",x);}}
 if let Ok(o)=std::env::var("SNAP"){let s=e.snapshot();for c in &s.controls{println!("{} out {:?} {:?}",c.name,c.output,c.measurement);}for n in &s.nodes{if ["feed_drum","separator","feed_furnace"].contains(&n.name.as_str()){println!("{n:?}")}}let _=o;}
}
