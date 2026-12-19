import {execFileSync,spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';
import {copyFileSync,mkdirSync,mkdtempSync,readdirSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {basename,join} from 'node:path';
import {auditRuntime,mcpSmoke} from './native-package.mjs';
import {requireVersion} from './release-policy.mjs';

export const portableName=version=>`multicad-${requireVersion(version)}-windows-x64.exe`;

export function verifyInvalidOption(executable,{cwd,env}={}){
  const invalid=spawnSync(executable,['--invalid-option'],{cwd,env,encoding:'utf8',timeout:30000});
  if(invalid.error)throw invalid.error;
  const expected='multicad: unsupported argument "--invalid-option"; see --help';
  if(invalid.status!==2||invalid.stdout!==''||invalid.stderr.trimEnd()!==expected){
    const {status,stdout,stderr}=invalid;
    throw new Error(`Expected exit 2, empty stdout and "${expected}" on stderr, received ${JSON.stringify({status,stdout,stderr}).slice(0,512)}`);
  }
}

export async function smokePortable(executable,{version,commit,validateDiagnostics}){
  const scratch=mkdtempSync(join(tmpdir(),'multicad-portable-'));
  try{
    const binaryDirectory=join(scratch,'standalone');
    const cwd=join(scratch,'working');
    const output=join(scratch,'output');
    const profile=join(scratch,'profile');
    const local=join(profile,'AppData','Local');
    const roaming=join(profile,'AppData','Roaming');
    const temp=join(scratch,'temp');
    for(const dir of [binaryDirectory,cwd,output,local,roaming,temp])mkdirSync(dir,{recursive:true});

    const file=basename(executable);
    const isolated=join(binaryDirectory,file);
    copyFileSync(executable,isolated);
    const {SystemRoot='C:\\Windows'}=process.env;
    // Drop runner toolchain search paths. An SDK or developer redistributable
    // somewhere on PATH cannot compensate for a missing runtime dependency.
    const overrides={PATH:`${join(SystemRoot,'System32')};${SystemRoot}`,TEMP:temp,TMP:temp,
      USERPROFILE:profile,HOME:profile,LOCALAPPDATA:local,APPDATA:roaming};
    const env=Object.fromEntries(Object.entries(process.env).filter(([key])=>{
      const upper=key.toUpperCase();
      return upper!=='MULTICAD_PORTABLE_RESOURCES'&&!Object.hasOwn(overrides,upper);
    }));
    Object.assign(env,overrides);
    const run=(args,options={})=>execFileSync(isolated,args,{
      cwd,env,encoding:'utf8',timeout:10*60*1000,maxBuffer:64*1024*1024,...options,
    })?.trim();

    auditRuntime(isolated);
    if(run(['--version'])!==`ToskCAD ${version}`)throw new Error('Standalone executable reports a different version');
    verifyInvalidOption(isolated,{cwd,env});
    const diagnostics=run(['--diagnostics']);
    validateDiagnostics(diagnostics,version,commit,'windows-x64');
    if(!/^Bundled resources: embedded\r?$/m.test(diagnostics))throw new Error('Standalone executable does not report embedded resources');
    if(!run(['--help']).includes('--notices'))throw new Error('Standalone help does not tell users how to read notices');
    const notices=run(['--notices']);
    if(!notices.includes('GNU GENERAL PUBLIC LICENSE')||!notices.includes('third-party.json')||!notices.includes('third-party/'))throw new Error('Standalone executable did not print embedded license texts and dependency notices');
    if(!run(['--self-test',output]).includes('Native runtime smoke check passed')){
      throw new Error('Missing Windows self-test completion receipt');
    }
    if(process.env.GITHUB_ACTIONS==='true'){
      // Exercise the real packaged window only on the Windows runner. The
      // shortcut and the project copy stay in the isolated test profile.
      const probe=fileURLToPath(new URL('./windows-desktop-smoke.ps1',import.meta.url));
      execFileSync(join(SystemRoot,'System32','WindowsPowerShell','v1.0','powershell.exe'),[
        '-NoProfile','-NonInteractive','-File',probe,isolated,join(output,'examples','drill-guide.tcd'),
      ],{cwd,env,timeout:240000,stdio:'inherit'});
    }
    const mcp=await mcpSmoke(isolated,{cwd,env,project:join(output,'examples','drill-guide.tcd'),exportDirectory:join(output,'export')});
    if(readdirSync(binaryDirectory).length!==1)throw new Error('Standalone smoke created companion files next to the executable');
    console.log(`Isolated Windows executable MCP smoke: ${JSON.stringify(mcp)}`);
  }finally{
    // Windows can briefly retain file handles after the smoke process exits.
    rmSync(scratch,{recursive:true,force:true,maxRetries:10,retryDelay:200});
  }
}
