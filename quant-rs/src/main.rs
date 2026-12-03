use std::collections::HashMap;
use std::env;
use std::error::Error;

use serde::Deserialize;
use tokio::time;
use chrono::Utc;
mod time_util;
mod notify;


/// 编译时将 config.toml 打包进二进制(路径相对于本文件 src/main.rs)
const EMBEDDED_CONFIG: &str = include_str!("../config.toml");

/// 每个工作日北京时间 10:00 查询一次
const NOTIFY_HOUR: u32 = 10;
const NOTIFY_MINUTE: u32 = 0;

const WEBHOOK_URL: &str = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=87a67860-86b1-4119-b3ed-bcd4e1cccd49";

fn default_threshold_bp() -> f64 {
    100.0
}

/// 配置文件结构
#[derive(Debug, Deserialize)]
struct Config {
    #[serde(default)]
    codes: Vec<String>,
    /// 波动阈值，单位:万分之几(100 = 1%)
    #[serde(default = "default_threshold_bp")]
    threshold_bp: f64,
}

fn parse_config(text: &str, source: &str) -> Result<Config, Box<dyn Error>> {
    toml::from_str(text).map_err(|e| format!("解析配置 {source} 失败: {e}").into())
}

/// 从外部文件读取配置(仅在使用 -c 时调用)
fn load_config(path: &str) -> Result<Config, Box<dyn Error>> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("读取配置文件 {path} 失败: {e}"))?;
    parse_config(&text, path)
}

/// 单只股票的行情快照
#[derive(Debug)]
struct Quote {
    code: String,
    name: String,
    price: f64,
    prev_close: f64,
    open: f64,
    high: f64,
    low: f64,
    change_pct: f64,
    time: String,
}

/// 将 6 位股票代码转换为带交易所前缀的代码(sh/sz/bj)。
/// 已带前缀的输入(如 sh600519)原样返回。
fn to_symbol(code: &str) -> Option<String> {
    let code = code.trim().to_lowercase();
    if code.starts_with("sh") || code.starts_with("sz") || code.starts_with("bj") {
        return Some(code);
    }
    if code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let prefix = match &code[..1] {
        "6" | "9" | "5" => "sh",
        "0" | "3" | "1" | "2" => "sz",
        "4" | "8" => "bj",
        _ => return None,
    };
    Some(format!("{prefix}{code}"))
}

/// 解析腾讯行情接口的一行: v_sh600519="1~贵州茅台~600519~当前价~昨收~今开~...";
fn parse_line(line: &str) -> Option<Quote> {
    let start = line.find('"')? + 1;
    let end = line.rfind('"')?;
    if end <= start {
        return None;
    }
    let f: Vec<&str> = line[start..end].split('~').collect();
    if f.len() < 35 {
        return None;
    }
    let num = |i: usize| f[i].parse::<f64>().unwrap_or(0.0);
    Some(Quote {
        name: f[1].to_string(),
        code: f[2].to_string(),
        price: num(3),
        prev_close: num(4),
        open: num(5),
        high: num(33),
        low: num(34),
        change_pct: num(32),
        time: f[30].to_string(),
    })
}

/// 批量获取行情(单次请求多个代码)
async fn fetch_quotes(
    client: &reqwest::Client,
    codes: &[String],
) -> Result<Vec<Quote>, Box<dyn Error>> {
    let symbols: Vec<String> = codes
        .iter()
        .filter_map(|c| {
            let s = to_symbol(c);
            if s.is_none() {
                eprintln!("忽略无效代码: {c}");
            }
            s
        })
        .collect();
    if symbols.is_empty() {
        return Ok(vec![]);
    }

    let url = format!("https://qt.gtimg.cn/q={}", symbols.join(","));
    let bytes = client.get(&url).send().await?.error_for_status()?.bytes().await?;
    // 接口返回 GBK 编码
    let (text, _, _) = encoding_rs::GBK.decode(&bytes);

    Ok(text.lines().filter_map(parse_line).collect())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    // 用法: rQuant [-c 外部配置文件] [代码...]
    // 优先级: 命令行代码 > -c 指定的文件 > 编译进二进制的 config.toml
    let mut config_path: Option<String> = None;
    let mut codes: Vec<String> = Vec::new();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "-c" || arg == "--config" {
            config_path = Some(args.next().ok_or("--config 缺少文件路径")?);
        } else {
            codes.push(arg);
        }
    }
    // 阈值始终来自配置；股票代码命令行优先
    let config = match &config_path {
        Some(path) => load_config(path)?,
        None => parse_config(EMBEDDED_CONFIG, "内置 config.toml")?,
    };
    let threshold_bp = config.threshold_bp;
    if codes.is_empty() {
        codes = config.codes;
    }
    if codes.is_empty() {
        return Err("未指定股票代码,请在 config.toml 中设置 codes".into());
    }
    if threshold_bp <= 0.0 {
        return Err("threshold_bp 必须大于 0".into());
    }
    println!("波动提醒阈值: 万分之{threshold_bp}");

    let client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0")
        .timeout(std::time::Duration::from_secs(10))
        .build()?;

    let mut ticker = time::interval(std::time::Duration::from_secs(30));
    let mut next_notify_secs : i64 = 0;
    // 每只股票的基准价: code -> 价格。首次获取的价格作为基准，触发提醒后更新为触发时的价格
    let mut baselines: HashMap<String, f64> = HashMap::new();
    loop {

        //启动时查询一次 或 每10点查询一次
        if Utc::now().timestamp() > next_notify_secs {
            next_notify_secs = time_util::next_day_timestamp(NOTIFY_HOUR, NOTIFY_MINUTE);
            match fetch_quotes(&client, &codes).await {
                Ok(quotes) if quotes.is_empty() => println!("未获取到任何行情数据"),
                Ok(quotes) => {
                    print_quotes(&quotes);
                    // 首次获取的数据作为基准价(已有基准的不覆盖)
                    seed_baselines(&quotes, &mut baselines);
                    // 构造并发送微信通知；发送失败只记录日志，不影响后续轮询
                    let content = build_notify_text(&quotes);
                    if let Err(e) = notify::send_wechat_text(&client, WEBHOOK_URL, &content).await {
                        eprintln!("微信通知发送失败: {e}");
                    }
                }
                Err(e) => eprintln!("查询失败: {e}"),
            }
        }

        ticker.tick().await;

        if !time_util::is_trading_time(None) {
            continue;
        }

        match fetch_quotes(&client, &codes).await {
            Ok(quotes) if quotes.is_empty() => println!("未获取到任何行情数据"),
            Ok(quotes) => {
                print_quotes(&quotes);
                // 对比基准价，波动达到阈值的股票汇总成一条微信通知
                let hits = detect_fluctuations(&quotes, &mut baselines, threshold_bp);
                if !hits.is_empty() {
                    let content = build_fluctuation_text(&hits);
                    if let Err(e) = notify::send_wechat_text(&client, WEBHOOK_URL, &content).await {
                        eprintln!("波动通知发送失败: {e}");
                    }
                }
            }
            Err(e) => eprintln!("查询失败: {e}"),
        }
    }
}

/// 达到阈值的波动记录
struct Fluctuation {
    name: String,
    code: String,
    price: f64,
    base: f64,
    change_bp: f64,
    time: String,
}

/// 为尚无基准的股票设置基准价(忽略无效价格)
fn seed_baselines(quotes: &[Quote], baselines: &mut HashMap<String, f64>) {
    for q in quotes {
        if q.price > 0.0 {
            baselines.entry(q.code.clone()).or_insert(q.price);
        }
    }
}

/// 对比基准价，返回波动达到阈值(万分之 threshold_bp)的股票，并把它们的基准价更新为现价。
/// 没有基准的股票会以当前价作为基准，本轮不触发。
fn detect_fluctuations(
    quotes: &[Quote],
    baselines: &mut HashMap<String, f64>,
    threshold_bp: f64,
) -> Vec<Fluctuation> {
    let mut hits = Vec::new();
    for q in quotes {
        if q.price <= 0.0 {
            continue; // 停牌或集合竞价阶段无有效价格
        }
        let base = *baselines.entry(q.code.clone()).or_insert(q.price);
        let change_bp = (q.price - base) / base * 10_000.0;
        if change_bp.abs() >= threshold_bp {
            baselines.insert(q.code.clone(), q.price);
            hits.push(Fluctuation {
                name: q.name.clone(),
                code: q.code.clone(),
                price: q.price,
                base,
                change_bp,
                time: q.time.clone(),
            });
        }
    }
    hits
}

/// 构造波动提醒的微信通知正文
fn build_fluctuation_text(hits: &[Fluctuation]) -> String {
    let mut s = String::from("股票波动提醒\n");
    if let Some(h) = hits.first() {
        s.push_str(&format!("时间: {}\n", fmt_quote_time(&h.time)));
    }
    for h in hits {
        s.push_str(&format!(
            "{}({}) 现价{:.2} 较基准{:.2} 波动{:+.2}%(万分之{:+.0})，基准已更新\n",
            h.name, h.code, h.price, h.base, h.change_bp / 100.0, h.change_bp
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(code: &str, price: f64) -> Quote {
        Quote {
            code: code.into(),
            name: "测试".into(),
            price,
            prev_close: 0.0,
            open: 0.0,
            high: 0.0,
            low: 0.0,
            change_pct: 0.0,
            time: "20261203100000".into(),
        }
    }

    #[test]
    fn first_price_becomes_baseline_then_rebase_on_hit() {
        let mut b = HashMap::new();
        // 首次: 只设基准，不触发
        assert!(detect_fluctuations(&[quote("600519", 100.0)], &mut b, 100.0).is_empty());
        assert_eq!(b["600519"], 100.0);
        // +0.5% 未达 1% 阈值
        assert!(detect_fluctuations(&[quote("600519", 100.5)], &mut b, 100.0).is_empty());
        assert_eq!(b["600519"], 100.0);
        // +1% 触发，基准更新为现价
        let hits = detect_fluctuations(&[quote("600519", 101.0)], &mut b, 100.0);
        assert_eq!(hits.len(), 1);
        assert_eq!(b["600519"], 101.0);
        // 下跌超过阈值同样触发(相对新基准)
        let hits = detect_fluctuations(&[quote("600519", 99.9)], &mut b, 100.0);
        assert_eq!(hits.len(), 1);
        assert_eq!(b["600519"], 99.9);
    }

    #[test]
    fn invalid_price_is_ignored() {
        let mut b = HashMap::new();
        assert!(detect_fluctuations(&[quote("600519", 0.0)], &mut b, 100.0).is_empty());
        assert!(b.is_empty());
    }
}

fn print_quotes(quotes: &[Quote]) {
    println!(
        "{:<8}{:<10}{:>10}{:>10}{:>10}{:>10}{:>10}{:>9}  {}",
        "代码", "名称", "现价", "昨收", "今开", "最高", "最低", "涨跌%", "时间"
    );
    for q in quotes {
        println!(
            "{:<8}{:<10}{:>10.2}{:>10.2}{:>10.2}{:>10.2}{:>10.2}{:>9.2}  {}",
            q.code, q.name, q.price, q.prev_close, q.open, q.high, q.low, q.change_pct, q.time
        );
    }
}

/// 把接口时间 20261203110227 格式化为 2026-12-03 11:02:27；格式不符则原样返回
fn fmt_quote_time(t: &str) -> String {
    if t.len() == 14 && t.is_ascii() {
        format!(
            "{}-{}-{} {}:{}:{}",
            &t[0..4], &t[4..6], &t[6..8], &t[8..10], &t[10..12], &t[12..14]
        )
    } else {
        t.to_string()
    }
}

/// 构造微信通知正文(纯文本，每只股票一行)
fn build_notify_text(quotes: &[Quote]) -> String {
    let mut s = String::from("A股行情\n");
    if let Some(q) = quotes.first() {
        s.push_str(&format!("时间: {}\n", fmt_quote_time(&q.time)));
    }
    for q in quotes {
        let sign = if q.change_pct > 0.0 { "+" } else { "" };
        s.push_str(&format!(
            "{}({}) 现价{:.2} 涨跌{}{:.2}% 最高{:.2} 最低{:.2}\n",
            q.name, q.code, q.price, sign, q.change_pct, q.high, q.low
        ));
    }
    s
}
