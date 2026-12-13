// Developer-only release-budget driver (Node.js is not a runtime dependency).
// Builds the `release_budgets` example, generates the four acceptance
// scenario projects plus the generated `large_plate_field` once, then
// measures each scenario in fresh processes and records wall-clock phases
// (plain and cached/incremental compiles) plus peak resident memory from
// /usr/bin/time.
//
//   node tools/release-budgets.mjs [--profile release|ci|dev] [--repeat N] [--label NAME] [--large ROWSxCOLUMNS]
//
// The large field defaults to 10x20 plates (600 features) for the release
// profile and 4x5 for the slower ci and dev profiles.
//
// Output: artifacts/benchmarks/<label>/report.json (git-ignored). The
// run directory must be new, including after an interrupted run. Choose a
// different label to repeat a measurement. The headless run excludes GUI frame times and idle CPU.
import {execFileSync,spawnSync} from 'node:child_process';
import {existsSync,lstatSync,mkdirSync,readFileSync,realpathSync,writeFileSync} from 'node:fs';
import {dirname,join,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import os from 'node:os';

const root=resolve(dirname(fileURLToPath(import.meta.url)),'..');
const scenarios=['makerspace','cabinetry_table','tool_case','control_desk','large_plate_field'];
// Keep the same single path component on POSIX and Windows. A trailing
// dot can alias a different directory on Windows, as can reserved devices.
function validLabel(value) {
  return typeof value === 'string' && /^[\w.-]*[\w-]$/.test(value)
    && !/^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(value);
}

function reserveRun(label) {
  let parent = realpathSync(root);
  for (const component of ['artifacts', 'benchmarks']) {
    const path = join(parent, component);
    try {
      mkdirSync(path);
    } catch (error) {
      if (error.code !== 'EEXIST') throw error;
    }
    const stat = lstatSync(path);
    if (!stat.isDirectory() || stat.isSymbolicLink() || realpathSync(path) !== path) {
      throw new Error('Expected a local benchmark directory at ' + path);
    }
    parent = path;
  }
  const output = resolve(parent, label);
  if (dirname(output) !== parent || output === parent) throw new Error('Invalid run directory');
  // Exclusive creation also rejects symlinks, dangling links and concurrent reruns.
  try {
    mkdirSync(output);
  } catch (error) {
    if (error.code !== 'EEXIST') throw error;
    throw new Error('Benchmark output already exists. Choose a new --label to preserve ' + output);
  }
  const reserved = lstatSync(output,{bigint:true});
  return () => {
    // A build may take minutes. Refuse a moved or redirected run before
    // starting a native worker that writes or replaces scenario exports.
    const current = lstatSync(output,{bigint:true});
    if (!current.isDirectory() || current.ino !== reserved.ino || current.dev !== reserved.dev
        || realpathSync(output) !== output) throw new Error('Benchmark directory changed during the run');
    return output;
  };
}

const options={profile:'release',repeat:3,label:new Date().toISOString().slice(0,10),large:null};
const argv=process.argv.slice(2);
for(let i=0;i<argv.length;i+=2){
  const [flag,value]=[argv[i],argv[i+1]];
  if(flag==='--profile'&&['release','ci','dev'].includes(value))options.profile=value;
  else if(flag==='--repeat'&&Number(value)>=1)options.repeat=Number(value);
  else if(flag==='--label'&&validLabel(value))options.label=value;
  else if(flag==='--large'&&/^[1-9]\d*x[1-9]\d*$/.test(value??''))options.large=value;
  else{console.error('Usage: release-budgets.mjs [--profile release|ci|dev] [--repeat N] [--label NAME] [--large ROWSxCOLUMNS]');process.exit(2);}
}
options.large??=options.profile==='release'?'10x20':'4x5';
process.env.MULTICAD_LARGE_FIELD=options.large;
const capture=(command,args)=>{try{return execFileSync(command,args,{cwd:root,encoding:'utf8',stdio:['ignore','pipe','ignore']}).trim();}catch{return null;}};
function machine(){
  const info={platform:process.platform,arch:process.arch,os_release:os.release(),cpus:os.cpus().length,memory_bytes:os.totalmem(),cpu_model:os.cpus()[0]?.model??null};
  if(process.platform==='darwin'){
    info.cpu_model=capture('sysctl',['-n','machdep.cpu.brand_string'])??info.cpu_model;
    info.hardware_model=capture('sysctl',['-n','hw.model']);
    info.physical_cores=Number(capture('sysctl',['-n','hw.physicalcpu']));
    info.performance_cores=Number(capture('sysctl',['-n','hw.perflevel0.physicalcpu']))||null;
    info.efficiency_cores=Number(capture('sysctl',['-n','hw.perflevel1.physicalcpu']))||null;
    info.memory_bytes=Number(capture('sysctl',['-n','hw.memsize']));
    info.macos=capture('sw_vers',['-productVersion']);
    info.power_source=capture('pmset',['-g','batt'])?.split('\n')[0]??null;
  }
  return info;
}
// Peak resident set size in bytes from the platform's time(1).
function timed(args){
  const timeArgs=process.platform==='darwin'?['-l']:process.platform==='linux'?['-v']:null;
  const result=timeArgs&&existsSync('/usr/bin/time')
    ?spawnSync('/usr/bin/time',[...timeArgs,...args],{cwd:root,encoding:'utf8',maxBuffer:256*1024*1024})
    :spawnSync(args[0],args.slice(1),{cwd:root,encoding:'utf8',maxBuffer:256*1024*1024});
  if(result.status!==0){
    process.stderr.write(result.stderr.split('\n').slice(-40).join('\n'));
    throw new Error(`${args.slice(1).join(' ')} failed with status ${result.status}`);
  }
  let rss=null;
  const mac=/^\s*(\d+)\s+maximum resident set size/m.exec(result.stderr);
  const linux=/Maximum resident set size \(kbytes\):\s*(\d+)/.exec(result.stderr);
  if(mac)rss=Number(mac[1]);else if(linux)rss=Number(linux[1])*1024;
  return rss;
}

const runDirectory=reserveRun(options.label);
const cargoProfile={release:['--release'],ci:['--profile','ci'],dev:[]}[options.profile];
execFileSync('cargo',['build','-p','multicad-app','--example','release_budgets','--locked','--offline',...cargoProfile],{cwd:root,stdio:'inherit'});
const metadata=JSON.parse(execFileSync('cargo',['metadata','--no-deps','--format-version','1','--locked','--offline'],{cwd:root,encoding:'utf8'}));
const binary=join(metadata.target_directory,{release:'release',ci:'ci',dev:'debug'}[options.profile],'examples',process.platform==='win32'?'release_budgets.exe':'release_budgets');

const output=runDirectory();
const report={
  generated_at:new Date().toISOString(),
  profile:options.profile,
  repeat:options.repeat,
  large_plate_field:options.large,
  commit:capture('git',['rev-parse','HEAD']),
  dirty:Boolean(capture('git',['status','--porcelain','--untracked-files=no'])),
  rustc:capture('rustc',['--version']),
  machine:machine(),
  generate:null,
  scenarios:{},
};
console.error(`Generating scenario projects in ${output}`);
const generateRss=timed([binary,'generate',runDirectory()]);
report.generate={peak_rss_bytes:generateRss,...JSON.parse(readFileSync(join(runDirectory(),'generate.json'),'utf8'))};
for(const scenario of scenarios){
  report.scenarios[scenario]=[];
  for(let run=0;run<options.repeat;run++){
    console.error(`Measuring ${scenario} (${run+1}/${options.repeat})`);
    const rss=timed([binary,'measure',scenario,runDirectory()]);
    report.scenarios[scenario].push({peak_rss_bytes:rss,...JSON.parse(readFileSync(join(runDirectory(),scenario,'measure.json'),'utf8'))});
  }
}
const destination=join(runDirectory(),'report.json');
writeFileSync(destination,JSON.stringify(report,null,2)+'\n',{flag:'wx'});
console.log(destination);
