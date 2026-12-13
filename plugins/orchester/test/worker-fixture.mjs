import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

// POSIX stand-in, placed only inside the test's temporary LOCALAPPDATA.
export function fakeWorker(home) {
  const dir = join(home, 'Orchester');
  mkdirSync(dir);
  writeFileSync(join(dir, 'orchester-desktop.exe'), `#!${process.execPath}
    const fs = require('node:fs');
    if (process.env.ORCHESTER_SLOT1_KEY || process.argv.slice(2).join(' ') !== '--chatgpt-worker') process.exit(1);
    fs.appendFileSync('calls', fs.readFileSync(0, 'utf8') + '\\n');
    process.stdout.write(fs.readFileSync('response'));
  `, { mode: 0o700 });
  return {
    respond: data => writeFileSync(join(home, 'response'), JSON.stringify(data)),
    calls: () => readFileSync(join(home, 'calls'), 'utf8').trim().split('\n').map(line => JSON.parse(line)),
  };
}
