// Count distinct *displayed* images during native camera drags. No frame files.
// node tools/render-preview-benchmark.mjs PATH_TO_MULTICAD [PROJECT.tcd ...]
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { once } from 'node:events';

const [binary, ...projects] = process.argv.slice(2);
if (!binary) throw Error('Pass the native executable path');
if (!projects.length) projects.push('examples/drill-guide.tcd', 'examples/cabinet.tcd');

for (const project of projects) {
  const root = mkdtempSync(join(tmpdir(), 'render-benchmark-'));
  try {
    const take = join(root, 'take.json');
    const output = join(root, 'capture');
    const steps = Array.from({length: 12}, (_,i) => i % 2 ? 'drag:900,350,380,350' : 'drag:380,350,900,350');
    writeFileSync(take, JSON.stringify({mode: 'Render', project, stream: true, steps: [...steps, 'wait:90']}));
    const child = spawn(binary, ['--record',take,output], {stdio:['ignore','pipe','inherit']});
    const frame = Buffer.alloc(1920*1080*4);
    const frames = [];
    let offset = 0;
    child.stdout.on('data', chunk => {
      for (let at=0; at<chunk.length;) {
        const n = Math.min(chunk.length-at, frame.length-offset);
        chunk.copy(frame,offset,at,at+n);
        offset += n;
        at += n;
        if (offset !== frame.length) continue;
        // Only model pixels below the pointer path and far from UI chrome.
        const hash = createHash('sha256');
        for (let y=560; y<770; y+=3) {
          hash.update(frame.subarray((y*1920+680)*4,(y*1920+1150)*4));
        }
        frames.push({time:performance.now(),hash:hash.digest('hex')});
        offset = 0;
      }
    });
    const [exit] = await once(child, 'close');
    if (exit !== 0 || offset) throw Error('Incomplete frame stream');
    const events = readFileSync(join(output,'events.jsonl'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
    const presses = events.filter(e=>e.next.includes('pressed: true'));
    if (presses.length !== steps.length) throw Error('Unexpected drag count');
    let elapsed = 0;
    let changes = 0;
    for (const {frame:f} of presses) {
      // The event applies on the next frame, with two held frames before motion.
      const end = events.find(e=>e.frame>f && e.next.includes('pressed: false')).frame-1;
      const start = f+3;
      elapsed += frames[end].time-frames[start].time;
      for(let i=start+1;i<=end;i++) if (frames[i].hash !== frames[i-1].hash) changes++;
    }
    const fps = changes*1000/elapsed;
    console.log({project,changes,elapsedMs:Math.round(elapsed),displayedFps:fps.toFixed(2)});
    if (!(fps>=10)) process.exitCode = 1;
  } finally {
    rmSync(root,{recursive:true,force:true});
  }
}
