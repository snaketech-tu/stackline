// Applies the saved theme before the first paint. A file of its own, because
// the Content-Security-Policy allows no inline scripts.
try {
  const t = localStorage.getItem('stackline-theme') ?? localStorage.getItem('swarmdash-theme')
  if (t === 'light' || t === 'dark') document.documentElement.dataset.theme = t
} catch (e) {}
