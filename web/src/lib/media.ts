// The file types Foto keeps; the same lists as foto-core's meta.rs.
const PHOTO = ['jpg', 'jpeg', 'png', 'heic', 'heif', 'avif', 'webp', 'gif', 'tif', 'tiff', 'bmp', 'dng', 'cr2', 'cr3', 'nef', 'arw', 'orf', 'rw2', 'raf', 'srw', 'pef'];
const VIDEO = ['mp4', 'mov', 'm4v', 'avi', 'mkv', '3gp', 'webm', 'mts', 'm2ts'];

export function extension(name: string): string {
  const i = name.lastIndexOf('.');
  return i < 0 ? '' : name.slice(i + 1).toLowerCase();
}

export function isMedia(name: string): boolean {
  const e = extension(name);
  return PHOTO.includes(e) || VIDEO.includes(e);
}

export function isVideo(name: string): boolean {
  return VIDEO.includes(extension(name));
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[i]}`;
}
