chrome.storage.local.set({devtools: 'page-loaded'});
chrome.devtools.panels.create('Probe', '', 'panel.html', p => chrome.storage.local.set({panel: p ? 'created' : 'null'}));
