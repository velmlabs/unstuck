// What the computer-use engine and the phone driver are built from, as one hash. Both builds write it beside what they
// made, and the app is only built when the two are the same (apps/desktop/src-tauri/build_source.rs): the engine refuses
// a driver of another version.
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const ENGINE_DIR = path.resolve(import.meta.dirname, '../../computer-use');
const PARTS = ['Cargo.toml', 'Cargo.lock', 'core/Cargo.toml', 'core/src', 'desktop/driver/Cargo.toml', 'desktop/driver/src', 'android/driver/build.sh', 'android/driver/src'];

export function sourceOf(dir = ENGINE_DIR) {
  const files = PARTS.filter((part) => fs.existsSync(path.join(dir, part))).flatMap((part) =>
    fs.statSync(path.join(dir, part)).isFile() ? part : fs.readdirSync(path.join(dir, part), { recursive: true }).map((f) => `${part}/${f.replaceAll('\\', '/')}`),
  );
  const hash = createHash('sha256');
  for (const file of files.sort()) {
    const whole = path.join(dir, file);
    if (fs.statSync(whole).isFile()) hash.update(`${file}\0${fs.readFileSync(whole, 'latin1').replaceAll('\r\n', '\n')}\0`, 'latin1');
  }
  return hash.digest('hex');
}
