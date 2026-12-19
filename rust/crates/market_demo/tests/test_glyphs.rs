// Copyright 2026 Roy Woods
use market_demo::glyphs::{
    make_glyph, Alerts, ChartSink, Ema, Glyph, LogReturn, Param, Params, RollingCorr, RollingVol,
    Sma,
};
use serde_json::{json, Value};
use std::collections::HashMap;

fn params(pairs: &[(&str, Param)]) -> Params {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

fn bars(closes: &[(&str, f64)]) -> Value {
    let mut m = serde_json::Map::new();
    for (s, c) in closes {
        m.insert(
            (*s).into(),
            json!({"ts": 60, "open": c, "high": c, "low": c, "close": c, "volume": 0}),
        );
    }
    Value::Object(m)
}

fn step_o(g: &mut dyn Glyph, inputs: HashMap<String, Value>) -> Value {
    g.step(&inputs).unwrap().remove("o").unwrap()
}

#[test]
fn test_sma_hand_values() {
    let mut g = Sma::new(&params(&[("n", Param::Int(3))])).unwrap();
    let outs: Vec<Value> = [1.0, 2.0, 3.0, 4.0]
        .into_iter()
        .map(|c| {
            let mut inp = HashMap::new();
            inp.insert("i".into(), bars(&[("SPY", c)]));
            step_o(&mut g, inp)["SPY"].clone()
        })
        .collect();
    assert_eq!(outs, vec![Value::Null, Value::Null, json!(2.0), json!(3.0)]);
}

#[test]
fn test_ema_hand_values() {
    let mut g = Ema::new(&params(&[("n", Param::Int(3))])).unwrap();
    let outs: Vec<f64> = [1.0, 2.0, 3.0, 4.0]
        .into_iter()
        .map(|c| {
            let mut inp = HashMap::new();
            inp.insert("i".into(), bars(&[("SPY", c)]));
            step_o(&mut g, inp)["SPY"].as_f64().unwrap()
        })
        .collect();
    let exp = [1.0, 1.5, 2.25, 3.125];
    for (a, b) in outs.iter().zip(exp) {
        assert!((a - b).abs() < 1e-12);
    }
}

#[test]
fn test_log_return_hand_values() {
    let mut g = LogReturn::new(&Params::new()).unwrap();
    let mut inp = HashMap::new();
    inp.insert("i".into(), bars(&[("SPY", 100.0)]));
    assert_eq!(step_o(&mut g, inp), json!({}));
    let mut inp = HashMap::new();
    inp.insert("i".into(), bars(&[("SPY", 110.0)]));
    let o = step_o(&mut g, inp);
    assert!((o["SPY"].as_f64().unwrap() - 1.1f64.ln()).abs() < 1e-12);
    let mut inp = HashMap::new();
    inp.insert("i".into(), bars(&[("QQQ", 50.0)]));
    assert_eq!(step_o(&mut g, inp), json!({}));
}

#[test]
fn test_rolling_vol_hand_values() {
    let mut g = RollingVol::new(&params(&[
        ("window", Param::Int(3)),
        ("ppy", Param::Int(4)),
    ]))
    .unwrap();
    for r in [0.01, 0.02] {
        let mut inp = HashMap::new();
        inp.insert("i".into(), json!({"SPY": r}));
        assert!(step_o(&mut g, inp)["SPY"].is_null());
    }
    let mut inp = HashMap::new();
    inp.insert("i".into(), json!({"SPY": 0.03}));
    let v = step_o(&mut g, inp)["SPY"].as_f64().unwrap();
    assert!((v - 0.02).abs() < 1e-12);
}

#[test]
fn test_rolling_corr_hand_values() {
    let mut g = RollingCorr::new(&params(&[("window", Param::Int(3))])).unwrap();
    for (a, b) in [(1.0, 2.0), (2.0, 4.0)] {
        let mut inp = HashMap::new();
        inp.insert("i".into(), json!({"SPY": a, "QQQ": b}));
        assert!(step_o(&mut g, inp).is_null());
    }
    let mut inp = HashMap::new();
    inp.insert("i".into(), json!({"SPY": 3.0, "QQQ": 6.0}));
    assert!((step_o(&mut g, inp).as_f64().unwrap() - 1.0).abs() < 1e-12);

    let mut g = RollingCorr::new(&params(&[("window", Param::Int(3))])).unwrap();
    let mut out = Value::Null;
    for (a, b) in [(1.0, 3.0), (2.0, 2.0), (3.0, 1.0)] {
        let mut inp = HashMap::new();
        inp.insert("i".into(), json!({"SPY": a, "QQQ": b}));
        out = step_o(&mut g, inp);
    }
    assert!((out.as_f64().unwrap() + 1.0).abs() < 1e-12);
    let mut inp = HashMap::new();
    inp.insert("i".into(), json!({"SPY": 9.0}));
    assert!((step_o(&mut g, inp).as_f64().unwrap() + 1.0).abs() < 1e-12);
}

#[test]
fn test_alerts_crossover_and_vol_spike_once() {
    let mut g = Alerts::new(&params(&[("volthresh", Param::Float(0.2))])).unwrap();
    let b = bars(&[("SPY", 10.0)]);
    let mut inp = HashMap::new();
    inp.insert("bars".into(), b.clone());
    inp.insert("fast".into(), json!({"SPY": 9.0}));
    inp.insert("slow".into(), json!({"SPY": 10.0}));
    inp.insert("vol".into(), json!({"SPY": 0.1}));
    assert_eq!(step_o(&mut g, inp), json!([]));
    let mut inp = HashMap::new();
    inp.insert("bars".into(), b.clone());
    inp.insert("fast".into(), json!({"SPY": 11.0}));
    inp.insert("slow".into(), json!({"SPY": 10.0}));
    inp.insert("vol".into(), json!({"SPY": 0.3}));
    let out = step_o(&mut g, inp);
    let kinds: Vec<_> = out
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["ma_cross_up", "vol_spike"]);
    let mut inp = HashMap::new();
    inp.insert("bars".into(), b);
    inp.insert("fast".into(), json!({"SPY": 9.0}));
    inp.insert("slow".into(), json!({"SPY": 10.0}));
    inp.insert("vol".into(), json!({"SPY": 0.4}));
    let out = step_o(&mut g, inp);
    let kinds: Vec<_> = out
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["ma_cross_down"]);
}

#[test]
fn test_chart_sink_is_bounded() {
    let mut g = ChartSink::new(&params(&[("maxlen", Param::Int(10))])).unwrap();
    for i in 0..50 {
        let mut inp = HashMap::new();
        inp.insert("bars".into(), json!({"SPY": {"ts": i, "close": 1.0}}));
        inp.insert(
            "alerts".into(),
            json!((0..10).map(|_| json!({"ts": i})).collect::<Vec<_>>()),
        );
        g.step(&inp).unwrap();
    }
    let s = g.snapshot().unwrap();
    assert_eq!(s["points"].as_array().unwrap().len(), 10);
    assert_eq!(s["points"].as_array().unwrap().last().unwrap()["ts"], 49);
    assert_eq!(s["alerts"].as_array().unwrap().len(), 200);
}

#[test]
fn test_params_validated() {
    assert!(Sma::new(&params(&[("n", Param::Int(0))])).is_err());
    assert!(Sma::new(&params(&[("n", Param::Int(1_000_000_000))])).is_err());
    assert!(Sma::new(&params(&[("n", Param::Str("5".into()))])).is_err());
    assert!(RollingVol::new(&params(&[("window", Param::Int(1))])).is_err());
    assert!(RollingCorr::new(&params(&[("a", Param::Str("TSLA".into()))])).is_err());
    assert!(RollingCorr::new(&params(&[
        ("a", Param::Str("SPY".into())),
        ("b", Param::Str("SPY".into()))
    ]))
    .is_err());
    assert!(Alerts::new(&params(&[("volthresh", Param::Float(f64::NAN))])).is_err());
}

#[test]
fn test_bad_inputs_rejected() {
    let mut g = Sma::new(&params(&[("n", Param::Int(2))])).unwrap();
    let mut inp = HashMap::new();
    inp.insert("i".into(), bars(&[("TSLA", 1.0)]));
    assert!(g.step(&inp).is_err());
    let mut inp = HashMap::new();
    inp.insert("i".into(), bars(&[("SPY", f64::NAN)]));
    assert!(g.step(&inp).is_err());
}

#[test]
fn test_make_glyph_unknown() {
    assert!(make_glyph("nope", &Params::new()).is_err());
}
