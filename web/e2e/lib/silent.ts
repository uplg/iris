// The bench plays its clips for real: the sound is cut at the browser's output, past everything
// the specs measure (the element's volume and `muted`, `captureStream()`, the Web Audio taps).
// WebKit has no such switch.

/** Playwright only passes it headless; the picture in picture specs are headed. */
export const SILENT_CHROME = ['--mute-audio'];

export const SILENT_FIREFOX = { 'media.volume_scale': '0.0' };
