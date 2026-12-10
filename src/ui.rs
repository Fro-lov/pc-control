use crate::win_api::RouterNetInfo;
use qrcode::render::svg;
use qrcode::QrCode;

pub fn render_qr_svg(url: &str) -> String {
    QrCode::new(url.as_bytes())
        .map(|c| {
            c.render::<svg::Color>()
                .min_dimensions(220, 220)
                .dark_color(svg::Color("#0f1117"))
                .light_color(svg::Color("#ffffff"))
                .build()
        })
        .unwrap_or_default()
}

pub fn render_qr_page(
    net: &RouterNetInfo,
    port: u16,
    token: &str,
    enabled: bool,
    device_name: Option<&str>,
    device_id: Option<&str>,
    was_activated: bool,
    ip_changed: bool,
    old_ip: Option<&str>,
) -> String {
    let primary_ip = net.lan_ip.as_str();
    let extra_ips = &net.extra_ips;
    let main_url = format!("http://{}:{}/auth?token={}", primary_ip, port, token);
    let main_svg = render_qr_svg(&main_url);
    let main_card = format!(
        r#"<div class="qr-card main">
            <div class="qr-ip">Wi-Fi / Роутер: {ip}:{port}</div>
            <div class="qr-box">{svg}</div>
            <div class="qr-url"><code>{url}</code></div>
        </div>"#,
        ip = escape_html(primary_ip),
        port = port,
        svg = main_svg,
        url = escape_html(&main_url),
    );

    let extra_block = if extra_ips.is_empty() {
        String::new()
    } else {
        let mut items = String::new();
        for ip in extra_ips {
            let u = format!("http://{}:{}/auth?token={}", ip, port, token);
            let s = render_qr_svg(&u);
            items.push_str(&format!(
                r#"<div class="qr-card">
                    <div class="qr-ip">{ip}:{port}</div>
                    <div class="qr-box">{svg}</div>
                    <div class="qr-url"><code>{url}</code></div>
                </div>"#,
                ip = escape_html(ip),
                port = port,
                svg = s,
                url = escape_html(&u),
            ));
        }
        format!(
            r#"<details class="extra-nets">
                <summary>Другие сети (VPN / доп. интерфейсы: {cnt})</summary>
                <div class="grid" style="margin-top:14px">{items}</div>
            </details>"#,
            cnt = extra_ips.len(),
            items = items
        )
    };

    let status_badge = if enabled {
        r#"<span class="badge ok">Сервер активен</span>"#
    } else {
        r#"<span class="badge off">Сервер на паузе (включите в трее)</span>"#
    };
    let ip_changed_banner = if ip_changed {
        let old_label = escape_html(old_ip.unwrap_or("прежний"));
        let new_label = escape_html(primary_ip);
        format!(
            r#"<div class="ip-alert">
                <b>Локальный IP компьютера изменился ({old_label} → {new_label})!</b><br>
                Отсканируйте QR-код на телефоне заново, чтобы обновить адрес. Чтобы это больше не повторялось — закрепите постоянный IP в роутере по инструкции ниже.
            </div>"#,
            old_label = old_label,
            new_label = new_label
        )
    } else {
        String::new()
    };

    let gw_html = match net.gateway_ip.as_deref() {
        Some(gw) => format!(
            r#"<a href="http://{gw}" target="_blank" style="color:#58a6ff">http://{gw}</a>"#,
            gw = escape_html(gw)
        ),
        None => "<code>192.168.0.1</code> или <code>192.168.1.1</code>".to_string(),
    };
    let mac_html = net
        .mac_addr
        .as_deref()
        .map(escape_html)
        .unwrap_or_else(|| "см. в настройках сети".to_string());
    let router_open_attr = if ip_changed { " open" } else { "" };
    let router_cls = if ip_changed {
        "extra-nets router-highlight"
    } else {
        "extra-nets"
    };
    let router_help_block = format!(
        r#"<details class="{cls}"{open_attr}>
            <summary>Как закрепить постоянный IP компьютера в роутере</summary>
            <div style="margin-top:12px;font-size:13px;color:#8b949e;line-height:1.6">
              1. Откройте настройки роутера в браузере: {gw_html}<br>
              2. Перейдите в раздел <b>LAN / DHCP → Резервация IP (DHCP Reservation / Привязка MAC и IP)</b>.<br>
              3. Добавьте правило с данными этого компьютера:<br>
              &nbsp;&nbsp;• <b>IP-адрес:</b> <code>{ip_esc}</code><br>
              &nbsp;&nbsp;• <b>MAC-адрес:</b> <code>{mac_html}</code>
            </div>
        </details>"#,
        cls = router_cls,
        open_attr = router_open_attr,
        gw_html = gw_html,
        ip_esc = escape_html(primary_ip),
        mac_html = mac_html,
    );

    let heading = match device_name {
        Some(n) => format!("Подключение устройства: {}", escape_html(n)),
        None => "Подключение смартфона к PC Control".to_string(),
    };

    let device_block = if let Some(did) = device_id {
        let dname = escape_html(device_name.unwrap_or("Мой телефон"));
        let did_esc = escape_html(did);
        let wait_html = if was_activated {
            r#"<div class="dev-wait" style="color:#56d364">Устройство уже активировано. Вы можете пересканировать QR-код или вернуться в пульт.</div>"#
        } else {
            r#"<div class="dev-wait" id="devWait">Ожидание сканирования QR-кода... После входа на телефоне эта страница автоматически вернётся в пульт.</div>"#
        };
        let poll_js = if was_activated {
            String::new()
        } else {
            r#"setInterval(async () => {
                try {
                  const r = await fetch('/api/devices/status?id=' + encodeURIComponent(devId));
                  if (r.ok) {
                    const d = await r.json();
                    if (d.activated) {
                      await saveDevName();
                      location.replace('/');
                    }
                  }
                } catch (e) {}
              }, 1500);"#.to_string()
        };
        format!(
            r#"<div class="dev-box">
                <label for="devName">Название устройства (если не менять — будет «Мой телефон»):</label>
                <div class="dev-row">
                  <input type="text" id="devName" value="{dname}" placeholder="Мой телефон">
                  <button type="button" onclick="saveDevName()">Сохранить</button>
                </div>
                {wait_html}
            </div>
            <script>
              const devId = "{did_esc}";
              async function saveDevName() {{
                const name = document.getElementById('devName').value.trim() || 'Мой телефон';
                await fetch('/api/devices/rename', {{
                  method: 'POST',
                  headers: {{'Content-Type':'application/json'}},
                  body: JSON.stringify({{ id: devId, name }})
                }});
              }}
              document.getElementById('devName').addEventListener('change', saveDevName);
              {poll_js}
            </script>"#,
            dname = dname,
            did_esc = did_esc,
            wait_html = wait_html,
            poll_js = poll_js,
        )
    } else {
        String::new()
    };

    format!(
        r#"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>PC Control — Подключение</title>
<style>
  body {{
    margin: 0; padding: 24px; background: #0d1117; color: #e6edf3;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  }}
  .wrap {{ max-width: 720px; margin: 0 auto; }}
  .head {{ display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 12px; margin-bottom: 18px; }}
  h1 {{ margin: 0; font-size: 21px; }}
  .badge {{ font-size: 13px; padding: 6px 12px; border-radius: 999px; font-weight: 600; }}
  .badge.ok {{ background: #1a472a; color: #56d364; border: 1px solid #2ea043; }}
  .badge.off {{ background: #491a1a; color: #ff7b72; border: 1px solid #da3633; }}
  .note {{
    background: #161b22; border: 1px solid #30363d; border-radius: 12px;
    padding: 14px 16px; margin-bottom: 18px; font-size: 14px; color: #8b949e; line-height: 1.5;
  }}
  .note b {{ color: #e6edf3; }}
  .grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(250px, 1fr)); gap: 16px; }}
  .qr-card {{
    background: #161b22; border: 1px solid #30363d; border-radius: 14px;
    padding: 18px; text-align: center;
  }}
  .qr-card.main {{ max-width: 360px; margin: 0 auto; border-color: #2b456b; }}
  .qr-ip {{ font-size: 15px; font-weight: 700; margin-bottom: 12px; color: #58a6ff; }}
  .qr-box {{ display: inline-block; background: #fff; padding: 12px; border-radius: 12px; }}
  .qr-url {{ margin-top: 12px; word-break: break-all; font-size: 11px; color: #8b949e; }}
  .extra-nets {{
    margin-top: 18px; background: #161b22; border: 1px solid #30363d;
    border-radius: 12px; padding: 12px 16px;
  }}
  .extra-nets summary {{ cursor: pointer; font-weight: 600; font-size: 13px; color: #8b949e; }}
  .actions {{ margin-top: 18px; display: flex; gap: 10px; flex-wrap: wrap; align-items: center; justify-content: center; }}
  button, .btn-link {{
    padding: 10px 16px; border-radius: 10px; border: 1px solid #30363d;
    background: #21262d; color: #e6edf3; font-weight: 600; cursor: pointer;
    text-decoration: none; font-size: 14px; display: inline-block;
  }}
  .btn-primary {{ background: #1f6feb; border-color: #1f6feb; color: #fff; }}
  button:hover, .btn-link:hover {{ opacity: .9; }}
  .dev-box {{
    background: #161b22; border: 1px solid #2b456b; border-radius: 12px;
    padding: 14px 16px; margin-bottom: 18px;
  }}
  .dev-box label {{ display: block; font-size: 13px; color: #8b949e; margin-bottom: 8px; }}
  .dev-row {{ display: flex; gap: 8px; }}
  .dev-row input {{
    flex: 1; padding: 10px 12px; border-radius: 10px; border: 1px solid #30363d;
    background: #0d1117; color: #e6edf3; font-size: 14px; outline: none;
  }}
  .dev-wait {{ margin-top: 10px; font-size: 12px; color: #58a6ff; }}
  .ip-alert {{
    background: #2b2111; border: 1px solid #9e6a03; color: #f2cc60;
    border-radius: 12px; padding: 14px 16px; margin-bottom: 18px; font-size: 14px; line-height: 1.5;
  }}
  .router-highlight {{ border-color: #9e6a03 !important; background: #1c1912 !important; }}
  .router-highlight summary {{ color: #f2cc60 !important; }}
</style>
</head>
<body>
<div class="wrap">
  <div class="head">
    <h1>{heading}</h1>
    {status_badge}
  </div>
  {ip_changed_banner}
  <div class="note">
    1. Отсканируйте QR-код камерой телефона (в домашнем Wi-Fi) и откройте ссылку в <b>Google Chrome</b>.<br>
    2. Если Windows спросила разрешение на доступ к сети — выберите <b>Частные сети</b> и нажмите Разрешить.
  </div>
  {device_block}
  {main_card}
  {router_help_block}
  {extra_block}
  <details class="extra-nets">
    <summary>Дополнительно (ручной токен и сброс)</summary>
    <div style="margin-top:12px;font-size:13px;color:#8b949e;line-height:1.6">
      Токен для ручного ввода: <code>{token_html}</code>
      <form method="POST" action="/qr/rotate" style="margin-top:10px">
        <button type="submit">Сбросить общий токен</button>
      </form>
    </div>
  </details>
  <div class="actions">
    <a class="btn-link btn-primary" href="/auth?token={token_html}">Открыть пульт на этом ПК</a>
    <button type="button" id="copyQrUrlBtn" data-url="{main_url_esc}">Копировать ссылку входа</button>
    <a class="btn-link" href="/faq">Частые вопросы (FAQ)</a>
    <a class="btn-link" href="/">← Назад в пульт</a>
  </div>
  <script>
    document.getElementById('copyQrUrlBtn').addEventListener('click', function() {{
      navigator.clipboard.writeText(this.dataset.url).then(() => {{ this.textContent = 'Скопировано!'; }});
    }});
  </script>
</div>
</body>
</html>"#,
        heading = heading,
        status_badge = status_badge,
        ip_changed_banner = ip_changed_banner,
        device_block = device_block,
        main_card = main_card,
        router_help_block = router_help_block,
        extra_block = extra_block,
        token_html = escape_html(token),
        main_url_esc = escape_html(&main_url)
    )
}

pub const LOGIN_HTML: &str = r###"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1">
<meta name="theme-color" content="#0d1117">
<title>PC Control — Вход</title>
<style>
  body {
    margin: 0; min-height: 100vh; display: flex; align-items: center; justify-content: center;
    padding: 18px; background: #0d1117; color: #e6edf3;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  }
  .card {
    width: 100%; max-width: 380px; background: #161b22; border: 1px solid #30363d;
    border-radius: 16px; padding: 22px;
  }
  h1 { margin: 0 0 8px; font-size: 20px; }
  p { margin: 0 0 16px; font-size: 13px; color: #8b949e; line-height: 1.45; }
  input {
    width: 100%; box-sizing: border-box; padding: 12px; border-radius: 10px;
    border: 1px solid #30363d; background: #0d1117; color: #e6edf3;
    font-size: 15px; margin-bottom: 12px; outline: none;
  }
  input:focus { border-color: #58a6ff; }
  button {
    width: 100%; padding: 12px; border: 0; border-radius: 10px;
    background: #1f6feb; color: #fff; font-size: 15px; font-weight: 600; cursor: pointer;
  }
  .err { color: #ff7b72; font-size: 13px; margin-top: 10px; display: none; }
</style>
</head>
<body>
  <div class="card">
    <h1>PC Control</h1>
    <p>Отсканируйте QR-код из трея на ПК или введите токен доступа вручную.</p>
    <input type="password" id="tok" placeholder="Токен доступа..." autocomplete="current-password">
    <button onclick="doLogin()">Войти</button>
    <div class="err" id="err"></div>
    <div style="margin-top:14px;text-align:center">
      <a href="/faq" style="color:#58a6ff;font-size:13px;text-decoration:none">Не получается войти? Частые вопросы (FAQ)</a>
    </div>
  </div>
<script>
async function doLogin() {
  const token = document.getElementById('tok').value.trim();
  const err = document.getElementById('err');
  err.style.display = 'none';
  try {
    const r = await fetch('/api/login', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ token })
    });
    if (r.ok) {
      location.replace('/');
    } else {
      const d = await r.json().catch(() => ({}));
      err.textContent = d.error || 'Неверный токен';
      err.style.display = 'block';
    }
  } catch (e) {
    err.textContent = 'Ошибка соединения';
    err.style.display = 'block';
  }
}
document.getElementById('tok').addEventListener('keydown', e => { if (e.key === 'Enter') doLogin(); });
</script>
</body>
</html>"###;

pub const DASHBOARD_HTML: &str = include_str!("dashboard.html");
pub const FAQ_HTML: &str = include_str!("faq.html");

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
