import {execFileSync} from 'node:child_process';
import {chmodSync, cpSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, readlinkSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {requireVersion} from './release-policy.mjs';

const cli = 'usr/bin/toskcad';
const app = 'usr/lib/toskcad';
const desktop = 'usr/share/applications/toskcad.desktop';
const icon = 'share/icons/hicolor/512x512/apps/toskcad.png';
const projectIcon = 'share/icons/hicolor/512x512/mimetypes/application-x-toskcad-project.png';
const mime = 'share/mime/packages/toskcad.xml';
const run = (command,args,cwd) => execFileSync(command,args,{cwd,encoding:'utf8'}).trim();

function architecture(target) {
  if(target==='linux-x64')return 'amd64';
  if(target==='linux-arm64')return 'arm64';
  throw new Error(`Unsupported Debian target: ${target}`);
}

export function debianName(version,target) {
  return `toskcad_${requireVersion(version)}_${architecture(target)}.deb`;
}

// In Debian ordering, a pre-release must sort before the final release.
const debianVersion = version => requireVersion(version).replace('-', '~');

function temporary(parent,action) {
  const directory=mkdtempSync(join(parent,'toskcad-deb-'));
  try{return action(directory);}
  finally{rmSync(directory,{recursive:true,force:true});}
}

// dpkg-shlibdeps determines the minimum ABI versions for the actual native
// build. The window system and graphics backends also load libraries at runtime.
function dependencies(binary,work) {
  mkdirSync(join(work,'debian'));
  writeFileSync(join(work,'debian/control'),
    'Source: toskcad\n\nPackage: toskcad\nArchitecture: any\nDescription: ToskCAD\n');
  const output=run('dpkg-shlibdeps',['-O',`-e${resolve(binary)}`],work);
  const linked=output.match(/^shlibs:Depends=(.+)$/m)?.[1];
  if(!linked)throw new Error('Missing native dependencies for ToskCAD');
  const dynamic=[
    'libegl1','libgl1','libvulkan1','libwayland-client0','libwayland-cursor0',
    'libwayland-egl1','libx11-6','libx11-xcb1','libxcb1','libxcursor1','libxi6',
    'libxkbcommon0','libxkbcommon-x11-0','libxrandr2','shared-mime-info',
  ];
  const declared=new Set(linked.split(/,\s*/).map(s=>s.split(/[ :]/)[0]));
  return [linked,...dynamic.filter(name=>!declared.has(name))].join(', ');
}

export function stageDebian(stage,root) {
  // Rust resolves resources relative to current_exe(). Keep the payload
  // together and expose the command via a relative symlink on PATH.
  const files=[
    ['toskcad',`${app}/toskcad`],
    ['resources',`${app}/resources`],
    ['BUILD-IDENTITY.txt',`${app}/BUILD-IDENTITY.txt`],
    ['BUILD-IDENTITY.json',`${app}/BUILD-IDENTITY.json`],
    ['README.txt','usr/share/doc/toskcad/README.txt'],
    ['resources/LICENSE','usr/share/doc/toskcad/copyright'],
    ['toskcad.desktop',desktop],
    [icon,`usr/${icon}`],
    [projectIcon,`usr/${projectIcon}`],
    [mime,`usr/${mime}`],
  ];
  for(const [from,to] of files) {
    const destination=join(root,to);
    mkdirSync(dirname(destination),{recursive:true});
    cpSync(join(stage,from),destination,{recursive:true});
  }
  chmodSync(join(root,app,'toskcad'),0o755);
  mkdirSync(dirname(join(root,cli)),{recursive:true});
  symlinkSync('../lib/toskcad/toskcad',join(root,cli));
}

export function debianControl(version,target,depends) {
  if(!depends||/[\r\n]/.test(depends))throw new Error('Invalid Debian dependencies');
  return `Package: toskcad
Version: ${debianVersion(version)}
Architecture: ${architecture(target)}
Maintainer: ToskCAD <kellertobias@users.noreply.github.com>
Section: graphics
Priority: optional
Depends: ${depends}
Recommends: mesa-vulkan-drivers, desktop-file-utils, xdg-desktop-portal, xdg-utils
Homepage: https://github.com/kellertobias/toskcad
Description: Parametric CAD for woodworking, engineering and architecture
 Design 3D models and assemblies, create technical drawings, and export
 fabrication files with the ToskCAD desktop application.
`;
}

export function writeDebianPayload(stage,scratch,version,target,depends) {
  const file=join(scratch,debianName(version,target));
  return temporary(scratch,work=>{
    const root=join(work,'root');
    stageDebian(stage,root);
    mkdirSync(join(root,'DEBIAN'));
    writeFileSync(join(root,'DEBIAN/control'),debianControl(version,target,depends));
    run('dpkg-deb',['--root-owner-group','-Zxz','-z4','--build',root,file]);
    return file;
  });
}

export function buildDebian(stage,scratch,version,target) {
  if(process.platform!=='linux'||run('dpkg',['--print-architecture'])!==architecture(target))
    throw new Error(`Debian packaging requires a native ${target} host`);
  return temporary(scratch,work=>{
    const deps=dependencies(join(stage,'toskcad'),work);
    const file=writeDebianPayload(stage,scratch,version,target,deps);
    const install=join(work,'extracted');
    run('dpkg-deb',['--extract',file,install]);
    const binary=resolve(install,cli);
    if(run(binary,['--version'],work)!==`ToskCAD ${version}`)
      throw new Error('Incorrect version in Debian package');
    run(binary,['--self-test',join(work,'self-test')],work);
    return file;
  });
}

function compareTrees(expected,actual,path='') {
  const left=join(expected,path),right=join(actual,path);
  const a=lstatSync(left),b=lstatSync(right);
  if(a.isDirectory()&&b.isDirectory()){
    const entries=readdirSync(left).sort();
    if(entries.join('\0')===readdirSync(right).sort().join('\0')){
      for(const name of entries)compareTrees(expected,actual,join(path,name));
      return;
    }
  }else if(a.isFile()&&b.isFile()&&(b.mode&0o7000)===0&&readFileSync(left).equals(readFileSync(right))){
    return;
  }else if(path===cli&&a.isSymbolicLink()&&b.isSymbolicLink()&&readlinkSync(left)===readlinkSync(right)){
    return;
  }
  throw new Error(`Debian package differs from the verified Linux archive at ${path||'/'}`);
}

export function verifyDebian(file,zipPath,version,target) {
  const name=debianName(version,target);
  if(!readFileSync(file).subarray(0,21).equals(Buffer.from('!<arch>\ndebian-binary')))
    throw new Error(`Not a Debian package: ${name}`);
  // Production and aggregate verification both run on Linux. Other hosts
  // can check the container header, descriptor and checksums without dpkg.
  if(process.platform!=='linux')return;
  temporary(tmpdir(),work=>{
    const actual=join(work,'actual'),expected=join(work,'expected');
    run('dpkg-deb',['--raw-extract',file,actual]);
    const depends=run('dpkg-deb',['--field',file,'Depends']);
    const metadata=join(expected,'DEBIAN');
    mkdirSync(metadata,{recursive:true});
    writeFileSync(join(metadata,'control'),debianControl(version,target,depends));
    const stem=`toskcad-${version}-${target}`;
    run('unzip',['-q',zipPath,'-d',join(work,'runtime')]);
    stageDebian(join(work,'runtime',stem),expected);
    compareTrees(expected,actual);
    if((lstatSync(join(actual,app,'toskcad')).mode&0o777)!==0o755)
      throw new Error('Debian executable must be mode 0755');
  });
}
