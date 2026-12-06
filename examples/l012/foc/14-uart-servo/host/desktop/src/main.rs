#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#[allow(dead_code)]
#[path = "../../../src/protocol.rs"]
mod protocol;
mod transport;
use dioxus::desktop::{Config, LogicalSize, WindowBuilder};
use dioxus::prelude::*;
use std::time::Duration;
use transport::{Action, Connection};

const CSS: &str = include_str!("../../style.css");
const WAVE_JS: &str = include_str!("../../wave.js");
const MODES: [&str; 4] = ["位置", "速度", "力矩", "MIT"];
const COMMAND_FIELDS: [&str; 7] = ["angle", "rpm", "iq", "kp", "kd", "maxRpm", "maxIq"];
const GAIN_FIELDS: [&str; 7] = [
    "idKp", "idKi", "iqKp", "iqKi", "speedKp", "speedKi", "posGain",
];
type Field = (String, f64, f64, f64, i32);
fn field(key: &str) -> &'static Field {
    use std::{collections::HashMap, sync::OnceLock};
    static FIELDS: OnceLock<HashMap<String, Field>> = OnceLock::new();
    &FIELDS.get_or_init(|| {
        let (_, json) = include_str!("../../fields.js")
            .split_once("const servoFields = ")
            .unwrap();
        serde_json::from_str(json.trim().trim_end_matches(';')).unwrap()
    })[key]
}
fn number(key: &str, raw: &str, limit: Option<i32>) -> Result<i32, String> {
    let (label, min, max, scale, _) = field(key);
    let (lo, hi) = limit.map_or((*min, *max), |n| (-f64::from(n), f64::from(n)));
    if let Ok(n) = raw.parse::<f64>() {
        let w = n * scale;
        if n >= lo && n <= hi && (w - w.round()).abs() <= 1e-7 {
            return Ok(w.round() as i32);
        }
    }
    Err(format!(
        "{label} 输入「{raw}」，允许 {lo} 至 {hi}，步长 {}",
        1. / scale
    ))
}
fn main() {
    dioxus::LaunchBuilder::desktop()
        .with_cfg(
            Config::new().with_window(
                WindowBuilder::new()
                    .with_title("L012 伺服调试")
                    .with_inner_size(LogicalSize::new(1040., 660.))
                    .with_min_inner_size(LogicalSize::new(640., 480.)),
            ),
        )
        .launch(App);
}
fn ports() -> Vec<String> {
    let mut names: Vec<_> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.port_name)
        .collect();
    names.sort_by_key(|n| {
        (
            !n.contains("usbmodem") && !n.contains("usbserial"),
            n.starts_with("/dev/tty."),
            n.clone(),
        )
    });
    names
}
fn drive(mode: u8, fields: &[String; 7], gains: &[String; 7]) -> Result<[u8; 23], String> {
    let mut c = protocol::Command::DEFAULT;
    c.mode = mode;
    let read = |i: usize, limit| number(COMMAND_FIELDS[i], &fields[i], limit);
    c.max_rpm = read(5, None)? as i16;
    c.max_iq = read(6, None)? as i16;
    if matches!(mode, 1 | 4) {
        c.angle = read(0, None)?;
    }
    if matches!(mode, 2 | 4) {
        c.rpm = read(1, Some(c.max_rpm.into()))? as i16;
    }
    if matches!(mode, 3 | 4) {
        c.iq = read(2, Some(c.max_iq.into()))? as i16;
    }
    if mode == 4 {
        c.kp = read(3, None)? as i16;
        c.kd = read(4, None)? as i16;
    }
    c.speed_kp = gains[4].parse().map_err(|_| "请读取速度 Kp")?;
    c.speed_ki = gains[5].parse().map_err(|_| "请读取速度 Ki")?;
    c.pos_gain = gains[6].parse().map_err(|_| "请读取位置 Kp")?;
    let mut b = [0; 23];
    c.encode(&mut b);
    protocol::Command::decode(&b).ok_or("指令超出设备参数范围")?;
    Ok(b)
}
#[component]
fn App() -> Element {
    let mut choices = use_signal(ports);
    let mut port = use_signal(|| choices.read().first().cloned().unwrap_or_default());
    let mut connection = use_signal(|| None::<Connection>);
    let mut ready = use_signal(|| false);
    let mut mode = use_signal(|| 2u8);
    let mut device_mode = use_signal(|| 0u8);
    let mut fields = use_signal(|| COMMAND_FIELDS.map(|k| field(k).4.to_string()));
    let mut gains = use_signal(|| GAIN_FIELDS.map(|k| field(k).4.to_string()));
    let mut group = use_signal(|| 0usize);
    let mut applied = use_signal(|| gains.read().clone());
    let mut flags = use_signal(|| 0u8);
    let mut fb = use_signal(|| (0i32, 0i16, 0i16));
    let mut notice = use_signal(String::new);
    let mut chart = use_signal(|| None::<document::Eval>);
    use_future(move || async move {
        loop {
            tokio::time::sleep(Duration::from_millis(32)).await;
            let mut failed = false;
            if let Some(c) = connection.read().as_ref() {
                let mut s = c.state.lock().unwrap();
                if *ready.peek() != s.ready {
                    ready.set(s.ready);
                }
                failed = s.failed;
                if let Some(b) = s.command.take() {
                    if let Some(cmd) = protocol::Command::decode(&b) {
                        mode.set(cmd.mode);
                        fields.set(
                            [
                                cmd.angle as f64 / 10.,
                                cmd.rpm.into(),
                                cmd.iq.into(),
                                cmd.kp as f64 / 100.,
                                cmd.kd as f64 / 100.,
                                cmd.max_rpm.into(),
                                cmd.max_iq.into(),
                            ]
                            .map(|v| v.to_string()),
                        );
                    }
                }
                if let Some(v) = s.gains.take() {
                    let v = std::array::from_fn(|i| {
                        if i < 4 {
                            v[i].to_string()
                        } else {
                            (v[i] as i16).to_string()
                        }
                    });
                    applied.set(v.clone());
                    gains.set(v);
                }
                if !s.notice.is_empty() {
                    notice.set(std::mem::take(&mut s.notice));
                }
                if *flags.peek() != s.flags {
                    flags.set(s.flags);
                }
                if *device_mode.peek() != s.mode {
                    device_mode.set(s.mode);
                }
                let feedback = (s.angle, s.rpm, s.iq);
                if *fb.peek() != feedback {
                    fb.set(feedback);
                }
                if !s.waves.is_empty() {
                    if let Some(js) = chart.read().as_ref() {
                        let _ = js.send(std::mem::take(&mut s.waves));
                    }
                }
            }
            if failed {
                ready.set(false);
                flags.set(0);
                device_mode.set(0);
                connection.set(None);
            }
        }
    });
    let send = move |a| {
        if let Some(c) = connection.read().as_ref() {
            let _ = c.actions.send(a);
        }
    };
    let state = *flags.read();
    let (angle, rpm, iq) = *fb.read();
    let running = state & 2 != 0;
    rsx! {
          style{"{CSS}"}
          main{
           header{h1{"L012 伺服调试"}
            if connection.read().is_none(){
             select{aria_label:"串口",value:"{port}",onchange:move|e|port.set(e.value()),for name in choices.read().iter(){option{value:"{name}","{name}"}}}
             button{onclick:move|_|{let v=ports();if !v.contains(&port.read()){port.set(v.first().cloned().unwrap_or_default());}choices.set(v);},"刷新"}
             button{disabled:port.read().is_empty(),onclick:move|_|{if let Some(js)=chart.read().as_ref(){let _=js.send("reset");}notice.set("连接中".into());connection.set(Some(Connection::open(port.read().clone())));},"连接"}
            }else{span{if ready(){"已连接 · 1 Mbps"}else{"连接中"}}button{onclick:move|_|{connection.set(None);ready.set(false);flags.set(0);device_mode.set(0);notice.set("已断开".into());},"断开"}}
           }
           section{class:"status",span{"设备模式  "{MODES.get(device_mode().wrapping_sub(1) as usize).unwrap_or(&"—").to_string()}} span{"功率桥  " if !ready(){"未知"}else if running{"MOE 已开启"}else{"已释放"}}
            strong{if state&4!=0{"驱动故障"}else if state&8!=0{"心跳超时"}}
           }
           section{class:"feedback",div{"多圈位置 °" b{"{angle as f64/10.0}"}}div{"实测速度 rpm" b{"{rpm}"}}div{"实测 Iq 计数" b{if running{"{iq}"}else{"—"}}}}
           section{id:"waves",onmounted:move|_|{
             let js=format!("{WAVE_JS}\nfor(;;){{const data=await dioxus.recv();if(data==='reset')scope.reset();else for(const frame of data)scope.ingest(Uint8Array.from(frame));}}");
             chart.set(Some(document::eval(&js)));
           },
           div{class:"scopeBody",div{class:"waveTools",strong{id:"waveState","等待波形"}span{id:"loss"}select{id:"span",aria_label:"显示时长",hidden:true,option{value:"2000","1 s"}option{value:"400","200 ms"}option{value:"100","50 ms"}}input{id:"pan",r#type:"range",min:0,max:0,hidden:true,aria_label:"冻结窗口位置"}button{id:"freeze","冻结"}}
           for (name,unit,id,legend) in [("三相电流","ADC 计数","phases","phaseLegend"),("PWM 指令占空比","%","pwm","pwmLegend"),("dq 电流","ADC 计数","dq","dqLegend")]{
              div{class:"plot",div{"{name} " small{"{unit}"}span{id:"{legend}"}}canvas{id:"{id}",aria_label:"{name}"}}
           }
           div{id:"timeAxis"}}
           div{class:"settings",section{id:"editor",          div{id:"modeRow",label{"指令模式"}select{value:"{mode}",onchange:move|e|{if let Ok(n)=e.value().parse(){mode.set(n);}},for (i,label) in MODES.into_iter().enumerate(){option{value:"{i+1}","{label}"}}}}
              div{id:"fields",for i in 0..7 {
                if i>=5 || mode()==4 || (mode()==1&&i==0) || (mode()==2&&i==1) || (mode()==3&&i==2){
                   label{"{field(COMMAND_FIELDS[i]).0}" input{r#type:"number",step:"any",value:"{fields.read()[i]}",oninput:move|e|fields.write()[i]=e.value()}}
                }
              }}
              footer{button{id:"apply",disabled:!ready(),onclick:move|_|match drive(mode(),&fields.read(),&applied.read()){
               Ok(b)=>send(Action::Drive(b)),Err(e)=>notice.set(e)},if state&1!=0{"应用更新"}else{"应用并使能"}}button{id:"release",disabled:!ready(),onclick:move|_|send(Action::Release),"释放"}}
    }
           aside{id:"gainPanel",
            div{class:"gainHead",h2{"环路增益"} select{aria_label:"调节环路",value:"{group}",onchange:move|e|group.set(e.value().parse().unwrap_or(0)),for (i,name) in ["Id","Iq","速度","位置"].into_iter().enumerate(){option{value:"{i}","{name}"}}}}
            for (g,name) in ["Id","Iq","速度","位置"].into_iter().enumerate(){
              div{class:if group()==g{"gainGroup selected"}else{"gainGroup"},strong{"{name}"}
               for i in (g*2)..(g*2+2).min(7){label{if i%2==0{"Kp"}else{"Ki"} input{aria_label:"{field(GAIN_FIELDS[i]).0}",r#type:"number",step:"1",value:"{gains.read()[i]}",oninput:move|e|gains.write()[i]=e.value()}}}
              }
            }
            button{disabled:!ready(),onclick:move|_|{
             let mut values=[0;7];
             for (i,s) in gains.read().iter().enumerate(){match number(GAIN_FIELDS[i],s,None){Ok(v)=>values[i]=v as u16,Err(e)=>{notice.set(e);group.set(i/2);return;}}}
             send(Action::Tune(values));
            },"应用参数"} } output{class:"message","{notice}"}
           }
           }
          }
        }
}

#[cfg(test)]
mod panel_tests {
    use super::*;

    #[test]
    fn command_uses_configured_limits_and_preserves_signed_mit_gain() {
        let mut fields = COMMAND_FIELDS.map(|k| field(k).4.to_string());
        let gains = GAIN_FIELDS.map(|k| field(k).4.to_string());
        for (i, v) in [
            (1, "950"),
            (2, "-300"),
            (3, "-25.75"),
            (5, "950"),
            (6, "300"),
        ] {
            fields[i] = v.into();
        }
        let bytes = drive(4, &fields, &gains).unwrap();
        let c = protocol::Command::decode(&bytes).unwrap();
        assert_eq!((c.rpm, c.iq, c.kp), (950, -300, -2575));
        fields[1] = "951".into();
        let err = drive(4, &fields, &gains).unwrap_err();
        assert!(err.contains("目标速度 rpm") && err.contains("951") && err.contains("950"));
        assert_eq!(number("speedKi", "-32768", None), Ok(-32768));
        assert_eq!(number("iqKi", "65535", None), Ok(65535));
        assert!(number("iqKi", "65536", None).is_err());
    }
}
