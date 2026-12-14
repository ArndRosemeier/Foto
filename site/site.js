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

// The download links point at releases/latest; fill in which version that is.
const REPO = 'ArndRosemeier/Foto';
fetch(`https://api.github.com/repos/${REPO}/releases/latest`)
  .then((r) => (r.ok ? r.json() : Promise.reject(r.status)))
  .then((release) => {
    const setup = release.assets.find((a) => a.name === 'Foto-Setup.exe');
    const mb = setup ? ` · ${(setup.size / 1048576).toFixed(0)} MB` : '';
    const date = new Date(release.published_at).toLocaleDateString(undefined, { year: 'numeric', month: 'long', day: 'numeric' });
    const text = `Version ${release.tag_name.replace(/^v/, '')} · ${date}${mb} · Windows 10 and 11, 64-bit`;
    document.querySelectorAll('[data-release]').forEach((el) => (el.textContent = text));
  })
  .catch((status) => {
    // No release yet: send the buttons to the releases page instead of a missing file.
    // (Other failures, like GitHub's rate limit, leave the direct links alone.)
    if (status !== 404) return;
    document.querySelectorAll('a[data-download]').forEach((a) => {
      a.href = `https://github.com/${REPO}/releases`;
    });
  });
