import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, rmSync } from 'node:fs';
import { constants, tmpdir } from 'node:os';
import { join } from 'node:path';

async function run(program, args) {
  const target = mkdtempSync(join(tmpdir(), 'multicad-cargo-target-'));
  try {
    const separateGroup = process.platform !== 'win32';
    const child = spawn(program, args, {
      detached: separateGroup,
      env: { ...process.env, CARGO_TARGET_DIR: target },
      stdio: ['ignore', 'inherit', 'inherit'],
    });
    const forwardSignal = signal => {
      if (child.pid === undefined) return;
      try {
        // On POSIX, the command and its build workers share the new group.
        process.kill(separateGroup ? -child.pid : child.pid, signal);
      } catch (error) {
        if (error.code !== 'ESRCH') throw error;
      }
    };
    process.on('SIGINT', forwardSignal);
    process.on('SIGTERM', forwardSignal);
    try {
      const [code, signal] = await once(child, 'close');
      return code ?? (128 + constants.signals[signal]);
    } finally {
      process.removeListener('SIGINT', forwardSignal);
      process.removeListener('SIGTERM', forwardSignal);
    }
  } finally {
    rmSync(target, { recursive: true, force: true, maxRetries: 3 });
  }
}

const [program, ...args] = process.argv.slice(2);
if (program) {
  try {
    process.exitCode = await run(program, args);
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
} else {
  console.error('Usage: node tools/with-temporary-cargo-target.mjs cargo <command> [arguments]');
  process.exitCode = 2;
}
