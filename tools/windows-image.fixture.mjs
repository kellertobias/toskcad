// Minimal PE32+ headers, one section and selected directory entries for the
// portable package contract. This fixture is never executed.
export function windowsImageFixture({direct='KERNEL32.dll',delayed,icon=true,machine=0x8664,subsystem=2}={}){
  const bytes=Buffer.alloc(0x800);
  const pe=0x80,optional=0x98,section=0x188;
  bytes.write('MZ');bytes.writeUInt32LE(pe,0x3c);bytes.write('PE\0\0',pe);
  bytes.writeUInt16LE(machine,pe+4);bytes.writeUInt16LE(1,pe+6);bytes.writeUInt16LE(0xf0,pe+20);
  bytes.writeUInt16LE(0x20b,optional);bytes.writeUInt16LE(subsystem,optional+68);bytes.writeUInt32LE(16,optional+108);
  bytes.writeUInt32LE(0x600,section+8);bytes.writeUInt32LE(0x1000,section+12);
  bytes.writeUInt32LE(0x600,section+16);bytes.writeUInt32LE(0x200,section+20);
  const directory=(index,rva,size)=>{
    const offset=optional+112+index*8;
    bytes.writeUInt32LE(rva,offset);bytes.writeUInt32LE(size,offset+4);
  };
  directory(1,0x1100,40);
  bytes.writeUInt32LE(0x1200,0x300+12);bytes.write(direct+'\0',0x400);
  if(delayed){
    directory(13,0x1140,64);
    bytes.writeUInt32LE(1,0x340);bytes.writeUInt32LE(0x1240,0x344);
    bytes.write(delayed+'\0',0x440);
  }
  if(icon){
    directory(2,0x1300,64);
    bytes.writeUInt16LE(2,0x500+14);
    bytes.writeUInt32LE(3,0x510);bytes.writeUInt32LE(0x80000020,0x514);
    bytes.writeUInt32LE(14,0x518);bytes.writeUInt32LE(0x80000030,0x51c);
  }
  return bytes;
}
