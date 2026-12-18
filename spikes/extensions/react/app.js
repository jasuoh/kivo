// Smallest React app for the React DevTools check (#19): a component tree App > Counter.
import {createElement as h, useState} from 'react';
import {createRoot} from 'react-dom/client';
function Counter({label}) { const [n, setN] = useState(0); return h('button', {onClick: () => setN(n + 1)}, label + ': ' + n); }
function App() { return h('div', null, h('h2', null, 'React app'), h(Counter, {label: 'clicks'})); }
const el = document.createElement('div'); document.body.prepend(el);
createRoot(el).render(h(App));
