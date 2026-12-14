/** ToskCAD model generator. Dimensions are millimeters. One plate per run. */
declare const cad: {
    /** Read a named, editable input or use its initial value. */
    input(name: string, initial: number): number;
    /** Sketch a rectangle on XY with the lower left corner at the origin. */
    rectangle(width: number, height: number): void;
    /** Extrude the rectangle along +Z. */
    extrude(thickness: number): void;
    /** Through holes equally spaced between the given edge offsets. */
    holePattern(diameter: number, columns: number, rows: number, insetX: number, insetY: number): void;
    log(message: string): void;
};
