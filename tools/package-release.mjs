import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {copyFileSync,existsSync,mkdirSync,mkdtempSync,readFileSync,readdirSync,realpathSync,renameSync,rmSync,statSync,writeFileSync} from 'node:fs';
import {dirname,join,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {requireCommit,requireVersion} from './release-policy.mjs';
import {packageTestArguments,workspaceDocTestArguments} from './native-test-shard.mjs';
import {buildDebian,debianName,verifyDebian} from './debian-package.mjs';
import {assembleRuntime,stageLegacyUpdate,auditRuntime,bundledExamplePath,collectNotices,createSourceTree,mcpSmoke,rustBuildArgs,stagePortableResources,verifyWindowsIcon} from './native-package.mjs';
import {checkDiagnostics,checkStaticCode} from './verify-rust-runtime.mjs';
import {portableName,smokePortable} from './windows-portable.mjs';
export {assembleRuntime} from './native-package.mjs';

const root=resolve(dirname(fileURLToPath(import.meta.url)),'..');
export const targets=Object.freeze(['linux-x64','linux-arm64','macos-arm64','windows-x64']);
export const outputDirectory=join(root,'artifacts/release');
const legacyName=name=>name.replace(/^toskcad-/,'multicad-');
const kind='native-development-host';
const windowsTarget='windows-x64';
const hostTarget=()=>`${{darwin:'macos',win32:'windows',linux:'linux'}[process.platform]}-${process.arch}`;
const run=(command,args,options={})=>execFileSync(command,args,{cwd:root,encoding:'utf8',stdio:['ignore','pipe','pipe'],...options})?.trim()??'';
export const digest=path=>createHash('sha256').update(readFileSync(path)).digest('hex');
export const archiveName=(version,target)=>`toskcad-${requireVersion(version)}-${target}.zip`;
export const sourceName=(version,target)=>`toskcad-${requireVersion(version)}-${target}-sources.zip`;
export function validateDescriptor(value,version,commit,target,archiveHash){
  requireVersion(version);requireCommit(commit);
  if(!targets.includes(target)||value.version!==version||value.tag!==`v${version}`||value.commit!==commit||value.target!==target||value.sha256!==archiveHash||value.archive!==archiveName(version,target)||value.kind!==kind||value.geometryBackend!=='rust'||Object.hasOwn(value,'nativeSourceHash')||value.sources?.archive!==sourceName(version,target)||!/^[a-f0-9]{64}$/.test(value.sources?.sha256??''))throw new Error(`Mismatched release asset identity for ${target}`);
}
function verifyChecksum(directory,asset,hash){
  const file=join(directory,asset);
  if(digest(file)!==hash||readFileSync(file+'.sha256','utf8')!==`${hash}  ${asset}\n`)throw new Error(`Checksum mismatch for ${asset}`);
  return file;
}
function verifyArchive(directory,asset,hash){
  const file=verifyChecksum(directory,asset,hash);
  if(readFileSync(file).subarray(0,4).toString('hex')!=='504b0304')throw new Error(`Not a ZIP archive: ${asset}`);
}
export function verifyPackageSet(directory,version,commit){
  requireVersion(version);requireCommit(commit);const allowed=new Set(['release-manifest.json']);
  const assets=targets.map(target=>{
    const name=archiveName(version,target),file=join(directory,name);
    if(!existsSync(file))throw new Error(`Missing required ${target} archive`);
    const descriptor=verifyPackage(directory,version,commit,target);
    for(const asset of [name,descriptor.sources.archive,descriptor.portable?.executable,descriptor.debian?.package,descriptor.legacy.archive,descriptor.legacy.executable].filter(Boolean)){allowed.add(asset);allowed.add(asset+'.sha256');}
    allowed.add(name+'.json');return descriptor;
  });
  const extras=readdirSync(directory).filter(name=>!allowed.has(name));if(extras.length)throw new Error(`Unexpected/stale release files: ${extras.join(', ')}`);
  return {version,tag:`v${version}`,commit,kind,geometryBackend:'rust',assets};
}
export function zip(parent,stem,archive){
  if(process.platform==='darwin')run('ditto',['-c','-k','--sequesterRsrc','--keepParent',join(parent,stem),archive]);
  else if(process.platform==='linux')run('zip',['-q','-r',archive,stem],{cwd:parent});
  else run('powershell.exe',['-NoProfile','-NonInteractive','-Command',"$ErrorActionPreference='Stop'; Compress-Archive -LiteralPath $env:MULTICAD_STAGE -DestinationPath $env:MULTICAD_ZIP -CompressionLevel Optimal"],{env:{...process.env,MULTICAD_STAGE:join(parent,stem),MULTICAD_ZIP:archive}});
}
function windowsZip(archive,operation,entry=''){
  const script=`$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.IO.Compression.FileSystem; $zip=[IO.Compression.ZipFile]::OpenRead($env:MULTICAD_ZIP); try { ${operation} } finally { $zip.Dispose() }`;
  return run('powershell.exe',['-NoProfile','-NonInteractive','-Command',script],{
    env:{...process.env,MULTICAD_ZIP:archive,MULTICAD_ENTRY:entry},maxBuffer:32*1024*1024,
  });
}
function readZipEntry(archive,entry){
  if(process.platform!=='win32')return run('unzip',['-p',archive,entry]);
  return windowsZip(archive,"$entries=@($zip.Entries | Where-Object { $_.FullName.Replace([char]92,[char]47) -ceq $env:MULTICAD_ENTRY }); if($entries.Count -ne 1) { throw 'Missing or duplicated archive identity entry' }; $reader=[IO.StreamReader]::new($entries[0].Open()); try { $reader.ReadToEnd() } finally { $reader.Dispose() }",entry);
}
function verifyPortable(directory,version,descriptor){
  const portable=descriptor.portable;
  if(portable?.executable!==portableName(version)||!/^[a-f0-9]{64}$/.test(portable.sha256??''))throw new Error('Missing or mismatched Windows standalone descriptor');
  const file=verifyChecksum(directory,portable.executable,portable.sha256);
  verifyWindowsIcon(file);
  const archive=join(directory,descriptor.archive),entry=descriptor.archive.slice(0,-4)+'/toskcad.exe';
  const hash=process.platform==='win32'
    ?windowsZip(archive,[
      '$entries=@($zip.Entries | Where-Object { $_.FullName.Replace([char]92,[char]47) -ceq $env:MULTICAD_ENTRY });',
      "if($entries.Count -ne 1) { throw 'Missing or duplicated Windows executable' };",
      '$stream=$entries[0].Open(); try {',
      '  $algorithm=[System.Security.Cryptography.SHA256]::Create(); try {',
      "    [System.BitConverter]::ToString($algorithm.ComputeHash($stream)).Replace('-','').ToLowerInvariant()",
      '  } finally { $algorithm.Dispose() }',
      '} finally { $stream.Dispose() }',
    ].join(' '),entry)
    :createHash('sha256').update(execFileSync('unzip',['-p',archive,entry],{maxBuffer:statSync(file).size+1024})).digest('hex');
  if(hash!==portable.sha256)throw new Error('Standalone executable differs from the verified Windows runtime archive');
}
function verifyEntries(archive,runtime){
  const entries=(process.platform==='win32'
    ?windowsZip(archive,'$zip.Entries | ForEach-Object FullName')
    :run('unzip',['-Z1',archive],{maxBuffer:32*1024*1024})).split(/\r?\n/);
  for(const entry of entries){
    const parts=entry.split(/[/\\]/),name=parts.at(-1),path=parts.join('/');
    if(parts.some(part=>['native-deps','multicad-native-build','thread-prototypes','native-foundation'].includes(part.toLowerCase()))
      ||/^(?:occt|opencascade).*\.(?:zip|tgz|tar(?:\.gz)?)$/i.test(name)
      ||/^(?:lib)?(?:tk[a-z0-9_]+|occt|opencascade).*\.(?:a|lib|dll|dylib|so(?:\.\d+)*)$/i.test(name)
      ||['native-dependencies.json','generate-thread-prototypes.mjs'].includes(name)
      ||/(?:^|\/)crates\/multicad-kernel\/(?:include\/|src\/.*\.(?:cpp|hpp|h)$|build\/no_occt\.rs$)/.test(path)
      ||(runtime&&/^occt-/i.test(name))){
      throw new Error(`Release archive contains a retired geometry asset: ${entry}`);
    }
  }
  return new Set(entries.map(entry=>entry.replaceAll('\\','/')));
}
function packageIdentity(version,commit,target){
  requireVersion(version);requireCommit(commit);
  if(!targets.includes(target))throw new Error(`Unsupported release target: ${target}`);
  return {version,tag:`v${version}`,commit,target,kind,geometryBackend:'rust'};
}
function requireIdentity(actual,expected){
  if(!actual||Object.entries(expected).some(([key,value])=>actual[key]!==value)||Object.hasOwn(actual,'nativeSourceHash'))throw new Error('Mismatched Rust release identity');
}
export function validateDiagnostics(diagnostics,version,commit,target){
  packageIdentity(version,commit,target);
  const [os,arch]=target.split('-'),rustArch={x64:'x86_64',arm64:'aarch64'}[arch];
  const [title,...lines]=diagnostics.split(/\r?\n/);
  const matches=(prefix,expected)=>{const values=lines.filter(line=>line.startsWith(prefix));return values.length===1&&values[0]===prefix+expected;};
  if(title!==`ToskCAD ${version}`||!matches('Target: ',`${os}/${rustArch}`)||!matches('Source commit: ',commit)||!matches('CAD kernel: ','ToskCAD Rust')||lines.some(line=>line.startsWith('OCCT source:')))throw new Error('Executable diagnostics do not identify the expected Rust release');
}
function rejectOCCTLibraries(libraries){
  if(!Array.isArray(libraries)||libraries.some(library=>typeof library!=='string'||/(?:^|[/\\\s])(?:lib)?(?:tk[a-z0-9]|occt|opencascade)/i.test(library)))throw new Error('Release contains an invalid runtime library or OpenCascade dependency');
}
export function verifyPackage(directory,version,commit,target){
  const expected=packageIdentity(version,commit,target);
  const name=archiveName(version,target),source=sourceName(version,target);
  const descriptor=JSON.parse(readFileSync(join(directory,name+'.json'),'utf8'));
  requireIdentity(descriptor,expected);
  validateDescriptor(descriptor,version,commit,target,digest(join(directory,name)));
  const sha=value=>typeof value==='string'&&/^[a-f0-9]{64}$/.test(value);
  if(descriptor.archive!==name||descriptor.sources?.archive!==source||!sha(descriptor.sha256)||!sha(descriptor.sources.sha256))throw new Error('Mismatched release archive descriptor');
  rejectOCCTLibraries(descriptor.runtimeLibraries);
  for(const [asset,hash] of [[name,descriptor.sha256],[source,descriptor.sources.sha256]]){
    verifyArchive(directory,asset,hash);
    const path=join(directory,asset);
    const stem=asset.slice(0,-4),entries=verifyEntries(path,asset===name);
    if(target===windowsTarget&&asset===source){
      for(const file of ['AppIcon.ico','LICENSE','examples/examples.json','library/library.json','third-party.json']){
        if(!entries.has(`${stem}/portable-resources/${file}`))throw new Error(`Missing Windows source reproduction input: ${file}`);
      }
    }
    const identity=JSON.parse(readZipEntry(path,stem+'/BUILD-IDENTITY.json'));
    requireIdentity(identity,expected);
  }
  const diagnostics=readZipEntry(join(directory,name),name.slice(0,-4)+'/BUILD-IDENTITY.txt');
  validateDiagnostics(diagnostics,version,commit,target);
  if(target===windowsTarget)verifyPortable(directory,version,descriptor);
  else if(Object.hasOwn(descriptor,'portable'))throw new Error('Unexpected non-Windows standalone descriptor');
  if(target.startsWith('linux-')){
    const deb=debianName(version,target);
    if(descriptor.debian?.package!==deb||!sha(descriptor.debian.sha256))throw new Error('Missing or mismatched Debian package');
    verifyDebian(verifyChecksum(directory,deb,descriptor.debian.sha256),join(directory,name),version,target);
  }else if(descriptor.debian)throw new Error('Unexpected non-Linux Debian package');
  const legacy=descriptor.legacy,archive=legacyName(name);
  if(legacy?.archive!==archive||!sha(legacy.sha256))throw new Error('Missing legacy update package');
  verifyArchive(directory,archive,legacy.sha256);
  const old=join(directory,archive),stem=archive.slice(0,-4);
  const binary=target===windowsTarget?'multicad.exe':target==='macos-arm64'?'MultiCAD.app/Contents/MacOS/multicad':'multicad';
  if(!verifyEntries(old,true).has(stem+'/'+binary))throw new Error('Legacy update executable missing');
  requireIdentity(JSON.parse(readZipEntry(old,stem+'/BUILD-IDENTITY.json')),expected);
  validateDiagnostics(readZipEntry(old,stem+'/BUILD-IDENTITY.txt'),version,commit,target);
  if(target===windowsTarget){
    if(legacy.executable!==legacyName(portableName(version)))throw new Error('Missing Windows upgrade executable');
    verifyChecksum(directory,legacy.executable,descriptor.portable.sha256);
  }else if(legacy.executable)throw new Error('Unexpected legacy standalone');
  return descriptor;
}
export async function buildPackage(version){
  requireVersion(version);
  if(run('git',['status','--porcelain','--untracked-files=no']))throw new Error('Commit tracked changes before packaging a source-identified release');
  const commit=requireCommit(run('git',['rev-parse','HEAD']));
  const target=hostTarget();
  if(!targets.includes(target))throw new Error(`Unsupported packaging host: ${target}`);
  const testArgs=packageTestArguments(process.env.MULTICAD_PACKAGE_TESTS??'full');
  const env={...process.env,MULTICAD_RELEASE_VERSION:version,MULTICAD_BUILD_COMMIT:commit};
  delete env.MULTICAD_PORTABLE_RESOURCES;
  run('cargo',['fetch','--locked'],{stdio:'inherit'});
  if(testArgs){
    run('cargo',testArgs,{env,stdio:'inherit'});
    run('cargo',workspaceDocTestArguments(),{env,stdio:'inherit'});
  }
  const output=outputDirectory;
  mkdirSync(output,{recursive:true});mkdirSync(join(root,'artifacts/staging'),{recursive:true});
  const scratch=mkdtempSync(join(root,'artifacts/staging/native-'));
  try{
    const name=archiveName(version,target),stem=name.slice(0,-4),stage=join(scratch,stem);
    const sources=sourceName(version,target),sourceStem=sources.slice(0,-4),source=join(scratch,sourceStem);
    const sourceMetadata=createSourceTree(source,commit,version);
    if(target===windowsTarget)env.MULTICAD_PORTABLE_RESOURCES=stagePortableResources(source,sourceMetadata);
    // Rebuild shipped workspace products with the exact identity and resources.
    run('cargo',['clean','--release','-p','multicad-app','-p','multicad-ui','-p','multicad-core','-p','multicad-kernel','-p','multicad-solver'],{stdio:'inherit'});
    run('cargo',['build',...rustBuildArgs],{env,stdio:'inherit'});
    const metadata=JSON.parse(run('cargo',['metadata','--no-deps','--format-version','1','--locked'],{env}));
    const binary=join(metadata.target_directory,'release',process.platform==='win32'?'toskcad.exe':'toskcad');
    if(run(binary,['--version'])!==`ToskCAD ${version}`)throw new Error('Compiled version does not match package');
    const identity=packageIdentity(version,commit,target);
    const layout=assembleRuntime(stage,binary,version);collectNotices(layout.resources,source,sourceMetadata);
    const runtimeLibraries=auditRuntime(layout.executable);
    rejectOCCTLibraries(runtimeLibraries);
    checkStaticCode(readFileSync(layout.executable));
    const diagnostics=run(layout.executable,['--diagnostics'],{cwd:scratch});
    validateDiagnostics(diagnostics,version,commit,target);checkDiagnostics(diagnostics);
    for(const folder of [stage,source])writeFileSync(join(folder,'BUILD-IDENTITY.json'),JSON.stringify(identity,null,2)+'\n');
    run(layout.executable,['--self-test',join(scratch,'smoke')],{cwd:scratch,stdio:'inherit'});
    // A copy keeps the sealed bundle unchanged while the packaged MCP server opens it.
    const mcp=join(scratch,'mcp-smoke');mkdirSync(mcp,{recursive:true});
    const project=join(mcp,'example.tcd');copyFileSync(bundledExamplePath(layout.resources),project);
    console.log(`Packaged MCP smoke: ${JSON.stringify(await mcpSmoke(layout.executable,{project,exportDirectory:join(mcp,'export'),cwd:scratch}))}`);
    const portableFiles=[];
    let portable;
    if(target===windowsTarget){
      const executable=portableName(version),file=join(scratch,executable);
      copyFileSync(layout.executable,file);
      await smokePortable(file,{version,commit,validateDiagnostics});
      portable={executable,sha256:digest(file)};
      portableFiles.push(executable,executable+'.sha256');
      writeFileSync(file+'.sha256',`${portable.sha256}  ${executable}\n`);
    }
    writeFileSync(join(stage,'BUILD-IDENTITY.txt'),diagnostics+'\n');
    zip(scratch,stem,join(scratch,name));zip(scratch,sourceStem,join(scratch,sources));
    const hash=digest(join(scratch,name)),sourceHash=digest(join(scratch,sources));
    const descriptor={...identity,archive:name,sha256:hash,sources:{archive:sources,sha256:sourceHash},runtimeLibraries,signing:process.platform==='darwin'?'ad-hoc, not notarized':'unsigned'};
    const additional=[];
    const checksum=asset=>{
      const hash=digest(join(scratch,asset));
      writeFileSync(join(scratch,asset+'.sha256'),hash+'  '+asset+'\n');
      additional.push(asset,asset+'.sha256');
      return hash;
    };
    if(target.startsWith('linux-')){
      buildDebian(stage,scratch,version,target);
      const deb=debianName(version,target);
      descriptor.debian={package:deb,sha256:checksum(deb)};
    }
    const archive=legacyName(name),legacyStem=archive.slice(0,-4);
    const legacyBinary=stageLegacyUpdate(stage,join(scratch,legacyStem));
    validateDiagnostics(run(legacyBinary,['--diagnostics'],{cwd:scratch}),version,commit,target);
    zip(scratch,legacyStem,join(scratch,archive));
    descriptor.legacy={archive,sha256:checksum(archive)};
    if(portable){
      descriptor.portable=portable;
      const alias=legacyName(portable.executable);
      copyFileSync(join(scratch,portable.executable),join(scratch,alias));
      checksum(alias);
      descriptor.legacy.executable=alias;
    }
    writeFileSync(join(scratch,name+'.json'),JSON.stringify(descriptor,null,2)+'\n');
    for(const [asset,sha] of [[name,hash],[sources,sourceHash]])writeFileSync(join(scratch,asset+'.sha256'),`${sha}  ${asset}\n`);
    verifyPackage(scratch,version,commit,target);
    for(const file of [name,name+'.json',name+'.sha256',sources,sources+'.sha256',...portableFiles,...additional])renameSync(join(scratch,file),join(output,file));
    if(run('git',['status','--porcelain','--untracked-files=no']))throw new Error('Packaging modified tracked files');
    console.log(JSON.stringify(descriptor,null,2));return descriptor;
  }finally{rmSync(scratch,{recursive:true,force:true});}
}
if(process.argv[1]&&realpathSync(process.argv[1])===realpathSync(fileURLToPath(import.meta.url))){
  const [action,version,commit,...extra]=process.argv.slice(2);
  try{
    if(extra.length)throw new Error('Unexpected arguments');
    if(action==='build'&&version&&!commit)await buildPackage(version);
    else if(action==='verify'&&version&&commit){const manifest=verifyPackageSet(outputDirectory,version,commit);writeFileSync(join(outputDirectory,'release-manifest.json'),JSON.stringify(manifest,null,2)+'\n');console.log(`Verified ${manifest.assets.length} native archives and matching sources for v${version} at ${commit}`);}
    else throw new Error('Usage: package-release.mjs build VERSION | verify VERSION COMMIT');
  }catch(error){console.error(error.message);process.exitCode=1;}
}
