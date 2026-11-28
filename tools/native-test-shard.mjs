import {execFileSync} from 'node:child_process';
import {mkdirSync} from 'node:fs';
import {dirname,join,resolve} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';

const root=resolve(dirname(fileURLToPath(import.meta.url)),'..');
export const exampleGeneratorFilter='generator_rebuilds_the_shipped_project';
// Pinned cargo-nextest release; CI installs exactly this version.
export const nextestVersion='0.9.152';
// CI compiles every workspace test once per platform into one archive. Each
// of this many runners extracts it and runs one count partition: nextest
// deals the tests out round-robin, so the runners together run every test
// exactly once.
export const testPartitions=4;
export const archiveName='nextest.tar.zst';
export function partitionArgument(partition,total=testPartitions){
  requirePartition(partition,total);
  return `count:${partition}/${total}`;
}
function requirePartition(partition,total){
  if(!Number.isInteger(total)||total<1)throw new Error(`Invalid partition count: ${total}`);
  if(!Number.isInteger(partition)||partition<1||partition>total)throw new Error(`Invalid test partition: ${partition}/${total}`);
}
// nextest runs every test in its own process across all cores. `test(...)`
// is a substring match, so the generator filter and its negation partition
// the suite exactly.
export function workspaceTestArguments(shard='full'){
  const args=['nextest','run','--workspace','--cargo-profile','ci','--locked','--no-fail-fast'];
  if(shard==='generators')args.push('-E',`test(${exampleGeneratorFilter})`);
  else if(shard==='remaining')args.push('-E',`not test(${exampleGeneratorFilter})`);
  else if(shard!=='full')throw new Error(`Unknown native test shard: ${shard}`);
  return args;
}
export function workspaceArchiveArguments(file){
  return ['nextest','archive','--workspace','--cargo-profile','ci','--locked','--archive-file',file];
}
// The archive is extracted so its `target/` lands where it was built (the
// workspace's own target directory). Tests that launch built executables
// use compile-time paths into that directory.
export function archiveRunArguments(file,partition){
  return ['nextest','run','--archive-file',file,'--workspace-remap','.','--extract-to','.','--extract-overwrite','--no-fail-fast','--partition',partitionArgument(partition)];
}
// Cargo creates CARGO_TARGET_TMPDIR (`target/tmp`) while building, but nextest
// archives do not contain it. Tests write scratch files and ledgers there, so
// a runner creates it before running an extracted archive.
export function prepareArchiveRun(workspace=root){
  const tmp=join(archiveTargetDirectory(workspace),'tmp');
  mkdirSync(tmp,{recursive:true});
  return tmp;
}
function cargo(args,options={}){
  return execFileSync('cargo',args,{cwd:root,maxBuffer:1<<30,...options});
}
// nextest stores the target directory as `target/`, and `archiveRunArguments`
// extracts it to the workspace's `target/`. Tests launch `multicad` through
// the compile-time CARGO_BIN_EXE path, so the archived binaries must be
// compiled in exactly that directory, not the configured `target/cargo`.
export function archiveTargetDirectory(workspace=root){
  return join(workspace,'target');
}
export function archiveWorkspace(directory){
  const targetDirectory=process.env.CARGO_TARGET_DIR&&resolve(process.env.CARGO_TARGET_DIR);
  const same=(a,b)=>process.platform==='win32'?a?.toLowerCase()===b.toLowerCase():a===b;
  if(!same(targetDirectory,archiveTargetDirectory()))throw new Error(`Set CARGO_TARGET_DIR=${archiveTargetDirectory()} to archive tests: extracted archives place binaries there`);
  mkdirSync(directory,{recursive:true});
  const file=join(directory,archiveName);
  cargo(workspaceArchiveArguments(file),{stdio:'inherit'});
  return file;
}
// nextest does not run doctests; keep them in the suite with libtest.
export function workspaceDocTestArguments(){
  return ['test','--workspace','--doc','--profile','ci','--locked'];
}
// Local packaging tests the full workspace first. In CI the package job runs
// with `gated`: the archive runs and doctests of the same commit gate
// publication, so the package job builds and smoke-checks only.
export function packageTestArguments(mode='full'){
  if(mode==='full')return workspaceTestArguments();
  if(mode==='gated')return null;
  throw new Error(`Unknown package test mode: ${mode}`);
}

if(process.argv[1]&&import.meta.url===pathToFileURL(resolve(process.argv[1])).href){
  const [mode='full',path,...extra]=process.argv.slice(2);
  try{
    if(mode!=='shard'&&extra.length)throw new Error('Unexpected arguments');
    if(mode==='archive'){
      if(!path)throw new Error('Usage: native-test-shard.mjs archive DIRECTORY');
      archiveWorkspace(resolve(path));
    }else if(mode==='shard'){
      const partition=Number(extra[0]);
      if(!path||extra.length!==1)throw new Error(`Usage: native-test-shard.mjs shard ARCHIVE PARTITION (1-${testPartitions})`);
      const args=archiveRunArguments(path,partition);
      prepareArchiveRun();
      cargo(args,{stdio:'inherit'});
    }else{
      if(path)throw new Error('Unexpected arguments');
      cargo(workspaceTestArguments(mode),{stdio:'inherit'});
    }
  }catch(error){
    console.error(error.message);
    process.exitCode=error.status??1;
  }
}
