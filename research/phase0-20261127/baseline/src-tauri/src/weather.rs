//! Weather is queried by Rust, not inferred from the language model's knowledge.
use serde_json::{json, Value};
use std::time::Duration;

pub(crate) async fn places(query: &str) -> Result<Value, String> {
    if query.trim().is_empty() || query.chars().count() > 128 {
        return Err("请提供不超过128字的城市名称。".into());
    }
    let url = reqwest::Url::parse_with_params(
        "https://geocoding-api.open-meteo.com/v1/search",
        &[("name", query), ("count", "5"), ("language", "zh")],
    )
    .map_err(|e| e.to_string())?;
    let data = get(url.clone()).await?;
    Ok(
        json!({"locations":data["results"],"source_url":url.as_str(),"instruction":"同名地区需确认用户目标；不得推断用户当前位置。"}),
    )
}

pub(crate) async fn current(latitude: f64, longitude: f64) -> Result<Value, String> {
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(-90.0..=90.0).contains(&latitude)
        || !(-180.0..=180.0).contains(&longitude)
    {
        return Err("天气坐标无效。".into());
    }
    let url = reqwest::Url::parse_with_params("https://api.open-meteo.com/v1/forecast", &[
        ("latitude",latitude.to_string()),("longitude",longitude.to_string()),
        ("current","temperature_2m,apparent_temperature,relative_humidity_2m,precipitation,weather_code,wind_speed_10m".into()),
        ("daily","temperature_2m_max,temperature_2m_min,precipitation_probability_max".into()),
        ("forecast_days","1".into()),("timezone","auto".into()),
    ]).map_err(|e| e.to_string())?;
    let data = get(url.clone()).await?;
    if !data["current"]["temperature_2m"].is_number() || !data["current"]["time"].is_string() {
        return Err("天气服务没有返回当前温度或时间，不能报告实时天气。".into());
    }
    Ok(
        json!({"weather":data,"source_url":url.as_str(),"retrieved_at":crate::models::now(),"attribution":"Open-Meteo 数值天气模型；current.time为服务返回的当地资料时间，不是现场实测。"}),
    )
}

async fn get(url: reqwest::Url) -> Result<Value, String> {
    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("天气请求失败：{e}"))?
        .error_for_status()
        .map_err(|e| format!("天气服务错误：{e}"))?;
    response
        .json()
        .await
        .map_err(|e| format!("天气响应无效：{e}"))
}
