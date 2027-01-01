import assert from 'node:assert/strict';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import {spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';
import { archiveName, sourceName, digest, targets, validateDescriptor, validateDiagnostics, verifyPackageSet, verifyPackage, zip } from './package-release.mjs';
import {debianName,writeDebianPayload} from './debian-package.mjs';
import {linuxDocumentIcons} from './native-package.mjs';
import {portableName} from './windows-portable.mjs';
import {windowsImageFixture} from './windows-image.fixture.mjs';

const version='1.2.3',commit='a'.repeat(40);
function legacyFixture(dir,stage,descriptor,bytes) {
  const {target,archive:name}=descriptor;
  const archive=name.replace('toskcad-','multicad-'),stem=archive.slice(0,-4),root=join(stage,stem);
  const binary=target==='windows-x64'?'multicad.exe':target==='macos-arm64'?'MultiCAD.app/Contents/MacOS/multicad':'multicad';
  mkdirSync(dirname(join(root,binary)),{recursive:true});
  writeFileSync(join(root,binary),bytes??'fixture');
  for(const id of ['BUILD-IDENTITY.txt','BUILD-IDENTITY.json'])
    writeFileSync(join(root,id),readFileSync(join(stage,name.slice(0,-4),id)));
  zip(stage,stem,join(dir,archive));
  const sha256=digest(join(dir,archive));
  writeFileSync(join(dir,archive+'.sha256'),sha256+'  '+archive+'\n');
  descriptor.legacy={archive,sha256};
  if(bytes){
    const alias=archive.replace('.zip','.exe');
    writeFileSync(join(dir,alias),bytes);
    writeFileSync(join(dir,alias+'.sha256'),digest(join(dir,alias))+'  '+alias+'\n');
    descriptor.legacy.executable=alias;
  }
}
function fixture({omitPortableSource}={}){
  const dir=mkdtempSync(join(tmpdir(),'multicad-package-contract-'));
  const stage=mkdtempSync(join(tmpdir(),'multicad-package-stage-'));
  try{
    for(const target of targets){
      const identity={version,tag:`v${version}`,commit,target,kind:'native-development-host',geometryBackend:'rust'};
      const name=archiveName(version,target),sources=sourceName(version,target);
      const windows=target==='windows-x64';
      const executable=windows?portableName(version):null;
      const bytes=windows?windowsImageFixture():null;
      for(const asset of [name,sources]){
        const stem=asset.slice(0,-4);mkdirSync(join(stage,stem));
        writeFileSync(join(stage,stem,'BUILD-IDENTITY.json'),JSON.stringify(identity));
        if(asset===name){
          const [os,arch]=target.split('-');
          writeFileSync(join(stage,stem,'BUILD-IDENTITY.txt'),`ToskCAD ${version}\nTarget: ${os}/${{x64:'x86_64',arm64:'aarch64'}[arch]}\nSource commit: ${commit}\nCAD kernel: ToskCAD Rust\n`);
          if(windows)writeFileSync(join(stage,stem,'toskcad.exe'),bytes);
          if(target.startsWith('linux-')){
            for(const input of ['toskcad','resources/LICENSE','toskcad.desktop','README.txt','share/icons/hicolor/512x512/apps/toskcad.png',...linuxDocumentIcons,'share/mime/packages/toskcad.xml']){
              const file=join(stage,stem,input);
              mkdirSync(dirname(file),{recursive:true});writeFileSync(file,input);
            }
            chmodSync(join(stage,stem,'toskcad'),0o755);
          }
        }else if(windows){
          for(const input of ['AppIcon.ico','LICENSE','examples/examples.json','library/library.json','third-party.json']){
            if(input===omitPortableSource)continue;
            const file=join(stage,stem,'portable-resources',input);
            mkdirSync(dirname(file),{recursive:true});writeFileSync(file,'embedded reproduction fixture');
          }
        }
        zip(stage,stem,join(dir,asset));
        writeFileSync(join(dir,asset+'.sha256'),`${digest(join(dir,asset))}  ${asset}\n`);
      }
      const descriptor={...identity,archive:name,sha256:digest(join(dir,name)),sources:{archive:sources,sha256:digest(join(dir,sources))},runtimeLibraries:[]};
      if(windows){
        writeFileSync(join(dir,executable),bytes);
        descriptor.portable={executable,sha256:digest(join(dir,executable))};
        writeFileSync(join(dir,executable+'.sha256'),`${descriptor.portable.sha256}  ${executable}\n`);
      }
      legacyFixture(dir,stage,descriptor,bytes);
      if(target.startsWith('linux-')){
        const deb=debianName(version,target);
        if(process.platform==='linux')writeDebianPayload(join(stage,name.slice(0,-4)),dir,version,target,'libc6');
        else writeFileSync(join(dir,deb),'!<arch>\ndebian-binary   ');
        const sha256=digest(join(dir,deb));
        descriptor.debian={package:deb,sha256};
        writeFileSync(join(dir,deb+'.sha256'),sha256+'  '+deb+'\n');
      }
      writeFileSync(join(dir,name+'.json'),JSON.stringify(descriptor));
    }
    return dir;
  }finally{rmSync(stage,{recursive:true,force:true});}
}

test('aggregate verification requires all four exact version/commit/target identities and is repeatable',()=>{
  const dir=fixture();try{
    const manifest=verifyPackageSet(dir,version,commit);assert.equal(manifest.assets.length,4);assert.equal(manifest.geometryBackend,'rust');
    const arm64=manifest.assets.find(asset=>asset.target==='linux-arm64');
    assert.equal(arm64.debian.package,'toskcad_1.2.3_arm64.deb');
    assert.equal(arm64.legacy.archive,'multicad-1.2.3-linux-arm64.zip');
    assert.equal(arm64.archive,archiveName(version,'linux-arm64'));
    assert.equal(arm64.sources.archive,sourceName(version,'linux-arm64'));
    const windows=manifest.assets.find(asset=>asset.target==='windows-x64');
    assert.deepEqual(windows.portable,{executable:portableName(version),sha256:digest(join(dir,portableName(version)))});
    assert.equal(windows.sources.archive,sourceName(version,'windows-x64'));
    writeFileSync(join(dir,'release-manifest.json'),JSON.stringify(manifest));
    assert.deepEqual(verifyPackageSet(dir,version,commit),manifest);
    rmSync(join(dir,arm64.archive));
    assert.throws(()=>verifyPackageSet(dir,version,commit),/Missing required linux-arm64 archive/);
  }finally{rmSync(dir,{recursive:true,force:true});}
});

test('Windows corresponding source must contain the inputs needed to reproduce the standalone executable',()=>{
  const dir=fixture({omitPortableSource:'library/library.json'});
  try{
    assert.throws(()=>verifyPackageSet(dir,version,commit),/Missing Windows source reproduction input: library\/library\.json/);
  }finally{rmSync(dir,{recursive:true,force:true});}
});

test('Windows standalone verification requires its checksum and the exact binary that passed archive verification',()=>{
  const dir=fixture();
  try{
    const executable=portableName(version),file=join(dir,executable);
    const descriptorFile=join(dir,archiveName(version,'windows-x64')+'.json');
    const descriptor=JSON.parse(readFileSync(descriptorFile,'utf8'));
    const verify=()=>verifyPackage(dir,version,commit,'windows-x64');
    // On Windows this reads and hashes the ZIP entry through the real PowerShell process.
    assert.deepEqual(verify().portable,descriptor.portable);
    writeFileSync(file+'.sha256','stale checksum');
    assert.throws(verify,/Checksum mismatch/);
    writeFileSync(file,Buffer.concat([readFileSync(file),Buffer.from('different binary')]));
    descriptor.portable.sha256=digest(file);
    writeFileSync(file+'.sha256',`${descriptor.portable.sha256}  ${executable}\n`);
    writeFileSync(descriptorFile,JSON.stringify(descriptor));
    assert.throws(verify,/differs from the verified Windows runtime archive/);
    rmSync(file);
    assert.throws(verify,/ENOENT/);
    delete descriptor.portable;
    writeFileSync(descriptorFile,JSON.stringify(descriptor));
    assert.throws(verify,/Missing or mismatched Windows standalone descriptor/);
  }finally{rmSync(dir,{recursive:true,force:true});}
});
test('aggregate verification rejects missing Debian packages and mismatched upgrade checksums',()=>{
  const dir=fixture();
  try{
    const old=join(dir,'multicad-1.2.3-linux-x64.zip.sha256');
    writeFileSync(old,'wrong');
    assert.throws(()=>verifyPackageSet(dir,version,commit),/Checksum mismatch/);
    rmSync(join(dir,'toskcad_1.2.3_amd64.deb'));
    assert.throws(()=>verifyPackageSet(dir,version,commit),/ENOENT/);
  }finally{rmSync(dir,{recursive:true,force:true});}
});
for(const scenario of ['missing target','changed bytes','wrong commit','wrong tag','stale asset','missing sources','changed sources'])test(`package validation rejects ${scenario}`,()=>{
  const dir=fixture();try{
    const file=join(dir,archiveName(version,targets[0]));
    if(scenario==='missing target')rmSync(file);
    if(scenario==='changed bytes')writeFileSync(file,'damaged');
    if(scenario==='wrong commit'){const d=JSON.parse(readFileSync(file+'.json'));d.commit='b'.repeat(40);writeFileSync(file+'.json',JSON.stringify(d));}
    if(scenario==='wrong tag'){const d=JSON.parse(readFileSync(file+'.json'));d.tag='v9.9.9';writeFileSync(file+'.json',JSON.stringify(d));}
    if(scenario==='stale asset')writeFileSync(join(dir,'old-release.zip'),'stale');
    if(scenario==='missing sources')rmSync(join(dir,sourceName(version,targets[0])));
    if(scenario==='changed sources')writeFileSync(join(dir,sourceName(version,targets[0])),'changed');
    assert.throws(()=>verifyPackageSet(dir,version,commit));
  }finally{rmSync(dir,{recursive:true,force:true});}
});

test('descriptor validation rejects an unknown target and invalid SemVer',()=>{
  assert.throws(()=>validateDescriptor({},version,commit,'unknown','hash'));
  assert.throws(()=>archiveName('../bad','linux-x64'));
});

const releaseTarget='macos-arm64';
const releaseIdentity={version,commit,target:releaseTarget,tag:`v${version}`,kind:'native-development-host',geometryBackend:'rust'};
const releaseDiagnostics=`ToskCAD ${version}\nTarget: macos/aarch64\nSource commit: ${commit}\nCAD kernel: ToskCAD Rust\n`;

test('release diagnostics demand exact version, commit, target and Rust-only kernel',()=>{
  const verify=text=>validateDiagnostics(text,version,commit,releaseTarget);
  verify(releaseDiagnostics);
  verify(releaseDiagnostics.replaceAll('\n','\r\n'));
  for(const text of [
    releaseDiagnostics.replace(version,'1.2.30'),
    releaseDiagnostics.replace(commit,'b'.repeat(40)),
    releaseDiagnostics.replace('macos/aarch64','macos/x86_64'),
    releaseDiagnostics.replace('ToskCAD Rust','OCCT 7.9.3 (statically linked)'),
    releaseDiagnostics+'OCCT source: stale\n',
    releaseDiagnostics+'CAD kernel: OCCT 7.9.3 (statically linked)\n',
  ])assert.throws(()=>verify(text),/diagnostics/);
});

test('release archive verification binds both ZIPs, binary diagnostics and the release descriptor',()=>{
  const dir=mkdtempSync(join(tmpdir(),'multicad-rust-release-'));
  try{
    const name=archiveName(version,releaseTarget);
    const source=name.replace(/\.zip$/,'-sources.zip');
    const runtimeIdentity=join(dir,name.slice(0,-4),'BUILD-IDENTITY.json');
    const runtimeDiagnostics=join(dir,name.slice(0,-4),'BUILD-IDENTITY.txt');
    const sourceIdentity=join(dir,source.slice(0,-4),'BUILD-IDENTITY.json');
    for(const stem of [name,source].map(file=>file.slice(0,-4)))mkdirSync(join(dir,stem));
    writeFileSync(runtimeIdentity,JSON.stringify(releaseIdentity));
    writeFileSync(runtimeDiagnostics,releaseDiagnostics);
    writeFileSync(sourceIdentity,JSON.stringify(releaseIdentity));
    const adapter=join(dir,source.slice(0,-4),'crates/multicad-ui/src');
    mkdirSync(adapter,{recursive:true});
    writeFileSync(join(adapter,'native_window.mm'),'#import <AppKit/AppKit.h>\n#import <Foundation/Foundation.h>\n');
    writeFileSync(join(adapter,'native_window.hpp'),'// retained macOS window adapter header\n');
    const archive=asset=>{
      const file=join(dir,asset);rmSync(file,{force:true});zip(dir,asset.slice(0,-4),file);
      const hash=digest(file);writeFileSync(file+'.sha256',`${hash}  ${asset}\n`);return hash;
    };
    const descriptor={...releaseIdentity,archive:name,sha256:archive(name),sources:{archive:source,sha256:archive(source)},runtimeLibraries:['/usr/lib/libSystem.B.dylib']};
    legacyFixture(dir,dir,descriptor);
    const writeDescriptor=()=>writeFileSync(join(dir,name+'.json'),JSON.stringify(descriptor));
    const verify=()=>verifyPackage(dir,version,commit,releaseTarget);
    writeDescriptor();
    assert.deepEqual(verify(),descriptor);
    assert.doesNotThrow(()=>validateDescriptor(descriptor,version,commit,releaseTarget,descriptor.sha256));

    descriptor.runtimeLibraries.push('/usr/lib/libTKernel.dylib');
    writeDescriptor();assert.throws(verify,/OpenCascade/);
    descriptor.runtimeLibraries.pop();
    descriptor.nativeSourceHash='c'.repeat(64);
    writeDescriptor();assert.throws(verify,/release identity/);
    delete descriptor.nativeSourceHash;

    writeFileSync(sourceIdentity,JSON.stringify({...releaseIdentity,commit:'b'.repeat(40)}));
    descriptor.sources.sha256=archive(source);
    writeDescriptor();assert.throws(verify,/release identity/);
    writeFileSync(sourceIdentity,JSON.stringify(releaseIdentity));
    descriptor.sources.sha256=archive(source);

    // Each fixture is an actual ZIP with updated valid hashes and identities.
    // Removing a retired artifact must restore admission without weakening the
    // manifest or binary identity contract.
    for(const [asset,path] of [
      [source,'artifacts/native-deps/occt-7.9.3.tar.gz'],
      [source,'crates/multicad-native-build/src/lib.rs'],
      [source,'crates/multicad-kernel/src/bridge.cpp'],
      [source,'crates/multicad-kernel/assets/thread-prototypes/m8.brep'],
      [source,'tools/generate-thread-prototypes.mjs'],
      [name,'resources/OCCT-LGPL-EXCEPTION.txt'],
      [name,'resources/native-dependencies.json'],
      [name,'lib/libTKernel.dylib'],
    ]){
      const leaf=join(dir,asset.slice(0,-4),path);
      const created=[];
      for(let parent=dirname(leaf);!existsSync(parent);parent=dirname(parent))created.push(parent);
      mkdirSync(dirname(leaf),{recursive:true});writeFileSync(leaf,'retired fixture');
      if(asset===name)descriptor.sha256=archive(asset);else descriptor.sources.sha256=archive(asset);
      writeDescriptor();assert.throws(verify,/retired geometry asset/);
      rmSync(leaf);for(const directory of created)rmSync(directory,{recursive:true});
      if(asset===name)descriptor.sha256=archive(asset);else descriptor.sources.sha256=archive(asset);
      writeDescriptor();assert.deepEqual(verify(),descriptor);
    }

    writeFileSync(runtimeDiagnostics,releaseDiagnostics.replace('ToskCAD Rust','OCCT'));
    descriptor.sha256=archive(name);
    writeDescriptor();assert.throws(verify,/diagnostics/);
    writeFileSync(runtimeDiagnostics,releaseDiagnostics);
    descriptor.sha256=archive(name);
    writeDescriptor();
    writeFileSync(join(dir,source+'.sha256'),'stale checksum');
    assert.throws(verify,/Checksum mismatch/);
  }finally{rmSync(dir,{recursive:true,force:true});}
});

test('retired packaging CLI modes cannot select a second build provider',()=>{
  for(const action of ['build-rust-candidate','verify-rust-candidate']){
    const result=spawnSync(process.execPath,[fileURLToPath(new URL('./package-release.mjs',import.meta.url)),action,version],{encoding:'utf8'});
    assert.equal(result.status,1);
    assert.match(result.stderr,/Usage: package-release.mjs build VERSION \| verify VERSION COMMIT/);
  }
});
