// Foto website: reveal on scroll, screenshot tabs, and the latest release's version and size.
document.documentElement.classList.add('js');

const seen = new IntersectionObserver(
  (entries) => {
    for (const e of entries) {
      if (e.isIntersecting) {
        e.target.classList.add('shown');
        seen.unobserve(e.target);
      }
    }
  },
  { threshold: 0.15 },
);
document.querySelectorAll('.reveal').forEach((el) => seen.observe(el));

const shot = document.getElementById('shot');
document.querySelectorAll('[data-shot]').forEach((tab) => {
  tab.addEventListener('click', () => {
    document.querySelectorAll('[data-shot]').forEach((t) => t.setAttribute('aria-selected', String(t === tab)));
    shot.classList.add('fading');
    setTimeout(() => {
      shot.src = `screenshots/${tab.dataset.shot}.png`;
      shot.onload = () => shot.classList.remove('fading');
    }, 200);
  });
});

// download/version.json is written with the installers (see PUBLISHING.md): show which version
// the buttons give. Without it the line keeps its plain text.
fetch('download/version.json', { cache: 'no-cache' })
  .then((r) => (r.ok ? r.json() : Promise.reject(r.status)))
  .then((v) => {
    const mb = v.setup_bytes ? ` · ${(v.setup_bytes / 1048576).toFixed(0)} MB` : '';
    const date = v.date
      ? ' · ' + new Date(`${v.date}T12:00:00`).toLocaleDateString(undefined, { year: 'numeric', month: 'long', day: 'numeric' })
      : '';
    const text = `Version ${v.version}${date}${mb} · Windows 10 and 11, 64-bit`;
    document.querySelectorAll('[data-release]').forEach((el) => (el.textContent = text));
  })
  .catch(() => {});
