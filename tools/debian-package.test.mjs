import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync, mkdirSync, mkdtempSync, readFileSync, readlinkSync, rmSync, statSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join} from 'node:path';
import test from 'node:test';
import {debianControl, debianName, stageDebian, verifyDebian, writeDebianPayload} from './debian-package.mjs';

const version='1.2.3',target='linux-x64',stem=`toskcad-${version}-${target}`;
const icon='share/icons/hicolor/512x512/apps/toskcad.png',mime='share/mime/packages/toskcad.xml';
const projectIcon='share/icons/hicolor/512x512/mimetypes/application-x-toskcad-project.png';
const viewerIcons=['dxf','step','3mf','obj'].map(extension=>`share/icons/hicolor/512x512/mimetypes/toskcad-${extension}.png`);

function fixture(t) {
  const dir=mkdtempSync(join(tmpdir(),'toskcad-debian-test-'));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const stage=join(dir,stem);
  for(const name of ['toskcad','multicad','toskcad.desktop','README.txt','BUILD-IDENTITY.txt','BUILD-IDENTITY.json',
    'resources/LICENSE','resources/examples/example.tcd','resources/library/library.json',icon,projectIcon,...viewerIcons,mime]){
    const path=join(stage,name);
    mkdirSync(dirname(path),{recursive:true});
    writeFileSync(path,name);
  }
  return {dir,stage};
}

test('Debian package names and metadata map the supported Linux architectures and preserve upgrade ordering',()=>{
  assert.equal(debianName(version,target),'toskcad_1.2.3_amd64.deb');
  assert.equal(debianName(version,'linux-arm64'),'toskcad_1.2.3_arm64.deb');
  assert.throws(()=>debianName(version,'windows-x64'),/Unsupported Debian target/);
  assert.throws(()=>debianName('../1',target),/SemVer/);
  const control=debianControl('1.2.3-rc.2','linux-arm64','libc6 (>= 2.38)');
  assert.match(control,/^Package: toskcad$/m);
  assert.match(control,/^Architecture: arm64$/m);
  assert.match(control,/^Version: 1\.2\.3~rc\.2$/m);
  assert.match(control,/^Depends: libc6 \(>= 2\.38\)$/m);
  assert.throws(()=>debianControl(version,target,'libc6\nDepends: other'),/Invalid Debian dependencies/);
});

test('Debian payload installs a working command, adjacent CAD resources and system desktop metadata',
  {skip:process.platform==='win32'},t=>{
    const {dir,stage}=fixture(t),root=join(dir,'root');
    stageDebian(stage,root);
    const command=join(root,'usr/bin/toskcad');
    assert.equal(readlinkSync(command),'../lib/toskcad/toskcad');
    assert.equal(statSync(command).mode&0o777,0o755);
    assert.equal(readFileSync(command,'utf8'),'toskcad');
    assert.equal(existsSync(join(root,'usr/bin/multicad')),false);
    for(const name of ['resources/examples/example.tcd','resources/library/library.json','BUILD-IDENTITY.json']){
      assert.equal(readFileSync(join(root,'usr/lib/toskcad',name),'utf8'),name);
    }
    for(const name of [mime,icon,projectIcon,...viewerIcons])assert.equal(readFileSync(join(root,'usr',name),'utf8'),name);
    assert.equal(readFileSync(join(root,'usr/share/applications/toskcad.desktop'),'utf8'),'toskcad.desktop');
  });

test('Debian packaging refuses to substitute the launcher when the project icon is missing',t=>{
  const {dir,stage}=fixture(t);
  rmSync(join(stage,projectIcon));
  assert.throws(()=>stageDebian(stage,join(dir,'root')),{code:'ENOENT',path:join(stage,projectIcon)});
});

test('Debian verification rejects renamed ZIPs',t=>{
  const {dir}=fixture(t),file=join(dir,debianName(version,target));
  writeFileSync(file,'PK\x03\x04');
  assert.throws(()=>verifyDebian(file,'',version,target),/Not a Debian package/);
});

test('Native dpkg roundtrip verifies metadata and every payload file against the runtime ZIP',
  {skip:process.platform!=='linux'},t=>{
    const {dir,stage}=fixture(t),archive=join(dir,stem+'.zip');
    execFileSync('zip',['-qr',archive,stem],{cwd:dir});
    const file=writeDebianPayload(stage,dir,version,target,'libc6');
    verifyDebian(file,archive,version,target);
    const other=writeDebianPayload(stage,dir,version,'linux-arm64','libc6');
    assert.throws(()=>verifyDebian(other,archive,version,target),/differs/);
    writeFileSync(join(stage,'resources/library/library.json'),'unrelated');
    writeDebianPayload(stage,dir,version,target,'libc6');
    assert.throws(()=>verifyDebian(file,archive,version,target),/differs/);
  });
