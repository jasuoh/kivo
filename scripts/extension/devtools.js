chrome.devtools.panels.create('Check', '', 'panel.html', () =>
  chrome.devtools.inspectedWindow.eval('location.origin', origin => fetch(origin + '/ext/panel')));
