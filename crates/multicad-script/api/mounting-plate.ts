/// <reference path="./toskcad.d.ts" />
const width: number = cad.input("Width", 120);
const height: number = cad.input("Height", 80);
const thickness: number = cad.input("Thickness", 6);
const diameter: number = cad.input("Hole diameter", 5);
const inset: number = cad.input("Edge offset", 10);

cad.rectangle(width, height);
cad.extrude(thickness);
cad.holePattern(diameter, 2, 2, inset, inset);
cad.log("Four mounting holes");
