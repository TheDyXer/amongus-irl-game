import qrcode from 'qrcode-generator';

/** The dark modules of `text` as one SVG path (one unit per module); `size` is the modules per side. */
export function qrPath(text: string): { path: string; size: number } {
  const code = qrcode(0, 'M'); // 0: the smallest type that fits
  code.addData(text);
  code.make();
  const size = code.getModuleCount();
  let path = '';
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) if (code.isDark(y, x)) path += `M${x} ${y}h1v1h-1z`;
  }
  return { path, size };
}
