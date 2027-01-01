//! What tapping one land costs the page, in its own processor time, so other programs hardly change
//! the answer. The four-seat case of `mockup/check-speed.mjs`, which takes about 16 ms on the
//! mock-up:
//!
//! ```sh
//! PLAY_CHROMIUM=/path/to/chrome cargo run --release -p play --example speed
//! ```

#[allow(dead_code)]
#[path = "../tests/support/mod.rs"]
mod support;

use std::collections::HashMap;
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use chromiumoxide::cdp::browser_protocol::input::{
    DispatchMouseEventParams, DispatchMouseEventType,
};
use chromiumoxide::cdp::browser_protocol::network::SetCookieParams;
use chromiumoxide::cdp::browser_protocol::performance::{
    EnableParams, EnableTimeDomain, GetMetricsParams,
};
use chromiumoxide::{Browser, BrowserConfig, Page};
use futures_util::StreamExt;
use play::{BROWSER_COOKIE, Config, Server, parse_listen_addr};
use serde_json::{Value, json};

const TAPS: u32 = 10;

/// Counts the updates the page hears, to know that every tap happened.
const COUNT: &str = r#"(() => {
  const Real = WebSocket;
  window.__updates = 0;
  window.WebSocket = class extends Real {
    constructor(url) {
      super(url);
      this.addEventListener('message', (e) => JSON.parse(e.data).type === 'update' && window.__updates++);
    }
  };
})();"#;

async fn eval(page: &Page, js: &str) -> Value {
    let result = page.evaluate(js).await.unwrap();
    result.value().cloned().unwrap_or_default()
}

async fn read(page: &Page) -> HashMap<String, f64> {
    let metrics = page.execute(GetMetricsParams::default()).await.unwrap();
    let metrics = metrics.result.metrics.iter();
    metrics.map(|m| (m.name.clone(), m.value)).collect()
}

/// `TAPS` spells of 400 ms, each begun by a tap of the card pointed at if `tap`.
async fn run(page: &Page, tap: bool) {
    let js = format!(
        "(async () => {{ for (let i = 0; i < {TAPS}; i++) {{ if ({tap}) document.body.dispatchEvent(new KeyboardEvent('keydown', {{ key: 't', bubbles: true }})); await new Promise((r) => setTimeout(r, 400)); }} }})()"
    );
    page.evaluate(js).await.unwrap();
}

#[tokio::main]
async fn main() {
    let chromium = std::env::var("PLAY_CHROMIUM").expect("PLAY_CHROMIUM must name a Chrome binary");
    let dir = std::env::temp_dir().join(format!("play-speed-{}", std::process::id()));
    let (server, _) = Server::open(Config {
        dir: dir.join("games"),
        seed: Some(1),
        ..Config::default()
    })
    .unwrap();
    let listener = server
        .bind(parse_listen_addr("127.0.0.1", 0).unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server.clone().serve(listener));
    let table = server.create_started(support::dealt(4, false)).unwrap();

    let config = BrowserConfig::builder()
        .chrome_executable(chromium)
        .no_sandbox()
        .user_data_dir(dir.join("chrome"))
        .args([
            "--disable-gpu",
            "--disable-dev-shm-usage",
            "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
        ])
        .build()
        .unwrap();
    let (mut browser, mut handler) = Browser::launch(config).await.unwrap();
    tokio::spawn(async move { while handler.next().await.is_some() {} });
    let page = browser.new_page("about:blank").await.unwrap();
    let screen = SetDeviceMetricsOverrideParams::new(1440, 800, 1.0, false);
    page.execute(screen).await.unwrap();
    page.evaluate_on_new_document(COUNT).await.unwrap();
    let url = format!("http://{addr}{}", table.join_link);
    let mut seat = SetCookieParams::new(BROWSER_COOKIE, table.seats[0].1.clone());
    seat.url = Some(url.clone());
    page.execute(seat).await.unwrap();
    page.goto(url).await.unwrap();

    let land = "document.querySelector('#me .tile[aria-label=\"Command Tower\"]')";
    while eval(&page, &format!("!!{land}")).await != json!(true) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let middle = format!(
        "(() => {{ const r = {land}.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }})()"
    );
    let [x, y]: [f64; 2] = serde_json::from_value(eval(&page, &middle).await).unwrap();
    let mouse = DispatchMouseEventParams::builder()
        .r#type(DispatchMouseEventType::MouseMoved)
        .x(x)
        .y(y);
    page.execute(mouse.build().unwrap()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;

    let ticks = EnableParams::builder().time_domain(EnableTimeDomain::ThreadTicks);
    page.execute(ticks.build()).await.unwrap();
    let a = read(&page).await;
    run(&page, false).await;
    let b = read(&page).await;
    run(&page, true).await;
    let c = read(&page).await;
    let heard = eval(&page, "window.__updates").await;
    assert_eq!(heard, json!(TAPS), "not every tap happened");

    // What the taps cost beyond the same spell spent idle.
    let per = |k: &str| ((c[k] - b[k]) - (b[k] - a[k])) * 1000.0 / f64::from(TAPS);
    let idle = (b["TaskDuration"] - a["TaskDuration"]) * 1000.0 / (f64::from(TAPS) * 0.4);
    println!(
        "4 seats: one tap {:.1} ms with its animation (script {:.1}, style {:.1}, layout {:.1}); layouts {:.1} per tap; idle {idle:.0} ms each second",
        per("TaskDuration"),
        per("ScriptDuration"),
        per("RecalcStyleDuration"),
        per("LayoutDuration"),
        (c["LayoutCount"] - b["LayoutCount"]) / f64::from(TAPS),
    );
    browser.close().await.unwrap();
    browser.wait().await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
