import {execFileSync} from 'node:child_process';
import {copyFileSync,mkdirSync,mkdtempSync,readdirSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {basename,join} from 'node:path';
import {auditRuntime,mcpSmoke} from './native-package.mjs';
import {requireVersion} from './release-policy.mjs';

export const portableName=version=>`multicad-${requireVersion(version)}-windows-x64.exe`;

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
    const diagnostics=run(['--diagnostics']);
    validateDiagnostics(diagnostics,version,commit,'windows-x64');
    if(!/^Bundled resources: embedded\r?$/m.test(diagnostics))throw new Error('Standalone executable does not report embedded resources');
    if(!run(['--help']).includes('--notices'))throw new Error('Standalone help does not tell users how to read notices');
    const notices=run(['--notices']);
    if(!notices.includes('GNU GENERAL PUBLIC LICENSE')||!notices.includes('third-party.json')||!notices.includes('third-party/'))throw new Error('Standalone executable did not print embedded license texts and dependency notices');
    run(['--self-test',output],{stdio:'inherit'});
    const mcp=await mcpSmoke(isolated,{cwd,env,project:join(output,'examples','drill-guide.tcd'),exportDirectory:join(output,'export')});
    if(readdirSync(binaryDirectory).length!==1)throw new Error('Standalone smoke created companion files next to the executable');
    console.log(`Isolated Windows executable MCP smoke: ${JSON.stringify(mcp)}`);
  }finally{
    // Windows can briefly retain file handles after the smoke process exits.
    rmSync(scratch,{recursive:true,force:true,maxRetries:10,retryDelay:200});
  }
}
