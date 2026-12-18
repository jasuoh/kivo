// Reports the service worker's findings, and later the DevTools/popup markers, in the title.
document.title = 'probe:cs-ran';
chrome.runtime.sendMessage('go').then(r => {
  const line = 'probe:' + JSON.stringify(r);
  document.title = line.slice(0, 900);
  const pre = document.createElement('pre'); pre.textContent = JSON.stringify(r, null, 1); document.body.append(pre);
}, e => { document.title = 'probe:sendMessage ERR ' + e.message; });
setInterval(async () => {
  const s = await chrome.storage.local.get(['devtools', 'panel', 'popup']);
  if (s.devtools || s.popup) document.title = 'probe-ui:' + JSON.stringify(s);
}, 1000);
