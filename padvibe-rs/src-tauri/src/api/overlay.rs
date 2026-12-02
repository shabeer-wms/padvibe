/// Self-contained OBS browser-source page served at `/overlay/timer`.
/// Query params (all optional, all validated against allow-lists before use):
/// `size` px, `color` hex, `bg` hex / `transparent` / color name, `host`, `port`.
pub fn overlay_html() -> &'static str {
    OVERLAY
}

const OVERLAY: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>PadVibe Timer</title>
  <style>
    * { margin: 0; padding: 0; box-sizing: border-box; }
    body {
      background: transparent;
      display: flex;
      align-items: center;
      justify-content: center;
      min-height: 100vh;
      overflow: hidden;
    }
    #timer {
      font-family: "Courier New", Courier, monospace;
      font-size: 96px;
      font-weight: 700;
      color: #ffffff;
      letter-spacing: 0.05em;
      line-height: 1;
      user-select: none;
    }
    #dot {
      display: inline-block;
      width: 8px;
      height: 8px;
      border-radius: 50%;
      background: #ff4444;
      margin-left: 10px;
      vertical-align: middle;
      margin-bottom: 10px;
      transition: background 0.3s;
    }
    #dot.live { background: #44ff88; }
  </style>
</head>
<body>
  <div>
    <span id="timer">--:--</span><span id="dot"></span>
  </div>
  <script>
    const p = new URLSearchParams(location.search);
    // Allow-list every param; anything that does not match falls back to the default.
    function pick(name, re, dflt) {
      const v = p.get(name);
      return v !== null && re.test(v) ? v : dflt;
    }
    const size  = pick("size",  /^[0-9]{1,4}$/, "96");
    const color = pick("color", /^[0-9a-fA-F]{3,8}$/, "ffffff");
    const bgRaw = p.get("bg") || "transparent";
    const bg    = /^#?[0-9a-fA-F]{3,8}$/.test(bgRaw) ? (bgRaw[0] === "#" ? bgRaw : "#" + bgRaw)
                : /^[A-Za-z]{3,20}$/.test(bgRaw) ? bgRaw : "transparent";
    let host = p.get("host");
    if (host === null || !/^[A-Za-z0-9._-]{1,253}$/.test(host)) {
      host = /^\[[0-9a-fA-F:]+\]$/.test(host || "") ? host : (location.hostname || "127.0.0.1");
    }
    const portRaw = pick("port", /^[0-9]{1,5}$/, "9697");
    const port = Number(portRaw) >= 1 && Number(portRaw) <= 65535 ? portRaw : "9697";

    const timerEl = document.getElementById("timer");
    const dotEl   = document.getElementById("dot");

    timerEl.style.fontSize = size + "px";
    timerEl.style.color    = "#" + color;
    document.body.style.background = bg;

    let retryMs = 1500;

    function connect() {
      const ws = new WebSocket("ws://" + host + ":" + port);

      ws.onopen = () => {
        dotEl.className = "live";
        retryMs = 1500;
      };

      ws.onmessage = (e) => {
        try {
          const d = JSON.parse(e.data);
          if (typeof d.formatted === "string") timerEl.textContent = d.formatted;
        } catch (_) {}
      };

      ws.onclose = () => {
        dotEl.className = "";
        setTimeout(connect, retryMs);
        retryMs = Math.min(retryMs * 1.5, 15000);
      };

      ws.onerror = () => ws.close();
    }

    connect();
  </script>
</body>
</html>"##;
