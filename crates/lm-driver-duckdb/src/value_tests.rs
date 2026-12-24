use super::*;
use duckdb::types::{Decimal, OrderedMap};

#[test]
fn value_to_json_all_variants() {
    assert_eq!(value_to_json(DuckValue::Null), Json::Null);
    assert_eq!(value_to_json(DuckValue::Boolean(true)), json!(true));
    assert_eq!(value_to_json(DuckValue::TinyInt(-7)), json!(-7));
    assert_eq!(value_to_json(DuckValue::SmallInt(-300)), json!(-300));
    assert_eq!(value_to_json(DuckValue::Int(-70000)), json!(-70000));
    assert_eq!(value_to_json(DuckValue::BigInt(-9000000000)), json!(-9000000000i64));
    assert_eq!(
        value_to_json(DuckValue::HugeInt(170141183460469231731687303715884105727)),
        json!("170141183460469231731687303715884105727")
    );
    assert_eq!(
        value_to_json(DuckValue::UHugeInt(340282366920938463463374607431768211455)),
        json!("340282366920938463463374607431768211455")
    );
    assert_eq!(value_to_json(DuckValue::UTinyInt(250)), json!(250));
    assert_eq!(value_to_json(DuckValue::USmallInt(60000)), json!(60000));
    assert_eq!(value_to_json(DuckValue::UInt(4000000000)), json!(4000000000u32));
    assert_eq!(
        value_to_json(DuckValue::UBigInt(18000000000000000000)),
        json!(18000000000000000000u64)
    );
    assert_eq!(value_to_json(DuckValue::Float(1.5)), json!(1.5));
    assert_eq!(value_to_json(DuckValue::Float(f32::NAN)), json!("NaN"));
    assert_eq!(value_to_json(DuckValue::Double(-2.25)), json!(-2.25));
    assert_eq!(value_to_json(DuckValue::Double(f64::INFINITY)), json!("inf"));
    assert_eq!(
        value_to_json(DuckValue::Decimal(Decimal::new(10, 2, -12345).unwrap())),
        json!("-123.45")
    );
    assert_eq!(value_to_json(DuckValue::Text("hi".into())), json!("hi"));
    assert_eq!(
        value_to_json(DuckValue::Blob(vec![0x00, 0xff])),
        json!("base64:AP8=")
    );
    assert_eq!(
        value_to_json(DuckValue::Geometry(vec![1, 2, 3])),
        json!("base64:AQID")
    );
    assert_eq!(value_to_json(DuckValue::Date32(0)), json!("1970-01-01"));
    assert_eq!(value_to_json(DuckValue::Date32(i32::MAX)), json!(i32::MAX));
    assert_eq!(value_to_json(DuckValue::Date32(i32::MIN)), json!(i32::MIN));
    assert_eq!(
        value_to_json(DuckValue::Interval { months: 1, days: 2, nanos: 3 }),
        json!("1 months 2 days 3 ns")
    );
    assert_eq!(
        value_to_json(DuckValue::List(vec![DuckValue::Int(1), DuckValue::Null])),
        json!([1, null])
    );
    assert_eq!(
        value_to_json(DuckValue::Array(vec![DuckValue::Text("a".into())])),
        json!(["a"])
    );
    assert_eq!(value_to_json(DuckValue::Enum("red".into())), json!("red"));
    assert_eq!(
        value_to_json(DuckValue::Struct(OrderedMap::from(vec![
            ("a".to_string(), DuckValue::Int(1)),
            ("b".to_string(), DuckValue::Text("x".into())),
        ]))),
        json!({"a": 1, "b": "x"})
    );
    assert_eq!(
        value_to_json(DuckValue::Map(OrderedMap::from(vec![(
            DuckValue::Text("k".into()),
            DuckValue::Int(9),
        )]))),
        json!([{"key": "k", "value": 9}])
    );
    assert_eq!(
        value_to_json(DuckValue::Union(Box::new(DuckValue::Int(5)))),
        json!(5)
    );
}

#[test]
fn timestamp_and_time_units_and_overflow() {
    // 2026-12-20 10:11:12 UTC 的各单位数值
    let secs = 1_767_225_072i64; // 2026-01-01 前后均可，只验格式与单位换算一致
    for (unit, v) in [
        (TimeUnit::Second, secs),
        (TimeUnit::Millisecond, secs * 1_000),
        (TimeUnit::Microsecond, secs * 1_000_000),
        (TimeUnit::Nanosecond, secs * 1_000_000_000),
    ] {
        let out = timestamp_json(unit, v);
        assert!(out.as_str().is_some_and(|s| s.len() >= 19), "{unit:?} {out}");
    }
    // 溢出回退原始数值
    assert_eq!(timestamp_json(TimeUnit::Second, i64::MAX), json!(i64::MAX));
    assert_eq!(timestamp_json(TimeUnit::Millisecond, i64::MAX), json!(i64::MAX));
    assert_eq!(timestamp_json(TimeUnit::Microsecond, i64::MIN), json!(i64::MIN));
    // 一天内时间各单位
    assert_eq!(time_json(TimeUnit::Second, 3661), json!("01:01:01"));
    assert_eq!(time_json(TimeUnit::Millisecond, 3_661_500), json!("01:01:01.500"));
    assert_eq!(time_json(TimeUnit::Microsecond, 3_661_000_001), json!("01:01:01.000001"));
    assert_eq!(time_json(TimeUnit::Nanosecond, 3_661_000_000_000), json!("01:01:01"));
    // 负数/超一天/溢出回退
    assert_eq!(time_json(TimeUnit::Second, -1), json!(-1));
    assert_eq!(time_json(TimeUnit::Second, 90_000), json!(90_000));
    assert_eq!(time_json(TimeUnit::Second, i64::MAX), json!(i64::MAX));
    // 经 value_to_json 的 Timestamp/Time64 分派
    assert_eq!(
        value_to_json(DuckValue::Time64(TimeUnit::Second, 3661)),
        json!("01:01:01")
    );
    assert!(value_to_json(DuckValue::Timestamp(TimeUnit::Second, secs))
        .as_str()
        .is_some());
}
