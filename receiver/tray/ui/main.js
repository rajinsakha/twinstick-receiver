const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);
let lastQr = '';

async function refresh() {
  let s;
  try { s = await invoke('status'); } catch (e) { $('error').hidden = false; $('error').textContent = String(e); return; }
  $('state').textContent = s.phone ? `Connected: ${s.phone}` : s.listening ? 'Waiting for phone' : 'Not running';
  $('state').classList.toggle('on', !!s.phone);
  if (s.qrSvg !== lastQr) { $('qr').innerHTML = s.qrSvg; lastQr = s.qrSvg; }
  $('name').textContent = s.name;
  $('code').textContent = s.code;
  $('addr').textContent = s.port ? `${s.ip}:${s.port}` : '';
  $('autostart').checked = s.autostart;
  $('error').hidden = !s.error;
  $('error').textContent = s.error || '';

  const warn = $('warn');
  if (s.os === 'macos' && !s.inputAllowed) {
    warn.hidden = false;
    warn.innerHTML = 'Allow Twinstick Receiver in <b>Privacy &amp; Security → Accessibility</b>, or keys and mouse do nothing. Then quit and reopen this app.<br><button class="btn" id="fix">Open settings</button>';
    $('fix').onclick = () => invoke('open_help', { which: 'accessibility' });
  } else if (s.os === 'windows' && s.listening && !s.gamepad) {
    warn.hidden = false;
    warn.innerHTML = 'Install the free ViGEmBus driver to appear as an Xbox controller. Until then your phone sends keys and mouse.<br><button class="btn" id="fix">Get ViGEmBus</button>';
    $('fix').onclick = () => invoke('open_help', { which: 'vigembus' });
  } else {
    warn.hidden = true;
  }
}

$('autostart').onchange = (e) => invoke('set_autostart', { on: e.target.checked }).then(refresh);
// Two taps instead of confirm(), which some webviews do not show.
let armed = null;
$('newcode').onclick = async () => {
  const b = $('newcode');
  if (!armed) {
    b.textContent = 'Phones must pair again. Tap to confirm';
    armed = setTimeout(() => { armed = null; b.textContent = 'New pairing code'; }, 4000);
    return;
  }
  clearTimeout(armed); armed = null; b.textContent = 'New pairing code';
  await invoke('new_code');
  refresh();
};
refresh();
setInterval(refresh, 1000);
