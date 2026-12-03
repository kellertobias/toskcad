// All distances are in stock-local millimeters. The stock code's fourth
// bit marks a triangle on one of the original broad faces.
fn stock_hash(cell: vec2<f32>) -> f32 {
    let p = fract(vec3(cell.xyx) * vec3(0.1031, 0.11369, 0.13787));
    let h = p + dot(p, p.yzx + 19.19);
    return fract((h.x + h.y) * h.z);
}

fn stock_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = smoothstep(vec2(0.0), vec2(1.0), fract(p));
    return mix(
        mix(stock_hash(cell), stock_hash(cell + vec2(1.0, 0.0)), f.x),
        mix(stock_hash(cell + vec2(0.0, 1.0)), stock_hash(cell + 1.0), f.x),
        f.y
    );
}

fn stock_rotation(p: vec2<f32>, angle: f32) -> vec2<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return vec2(c * p.x + s * p.y, c * p.y - s * p.x);
}

fn stock_project(p: vec3<f32>, n: vec3<f32>) -> vec2<f32> {
    if n.z >= max(n.x, n.y) { return p.xy; }
    if n.y >= n.x { return p.xz; }
    return p.yz;
}

fn warm_wood(p: vec3<f32>, n: vec3<f32>, footprint: f32) -> vec3<f32> {
    let growth = p.y * 0.79 + p.z * 0.22
        + 6.0 * stock_noise(vec2(p.x / 96.0, p.y / 33.0))
        + 1.3 * stock_noise(vec2(p.x / 29.0, p.y / 13.0));
    let grain = smoothstep(0.16, 0.74, cos(growth));
    let fine = stock_noise(vec2(p.x / 22.0, (p.y + p.z * 0.38) * 1.18));
    let long_value = 0.69 + (0.25 * grain + 0.13 * fine) * (1.0 - smoothstep(0.8, 5.5, footprint));
    let r = length(vec2(p.y + 21.0, p.z + 34.0));
    let winter = smoothstep(0.12, 0.83, cos(r * 2.43 + stock_noise(p.yz / 5.0)));
    let saw = stock_noise(p.yz * 1.35);
    let end_value = 0.61 + (0.34 * winter + 0.11 * saw) * (1.0 - smoothstep(0.5, 3.8, footprint));
    let across = smoothstep(0.72, 0.93, n.x);
    return mix(vec3(0.82, 0.60, 0.36) * long_value, vec3(0.78, 0.52, 0.28) * end_value, across);
}

// Two offset fields of irregular, overlapping chips for the board faces.
fn chip_field(p: vec2<f32>, cell_size: f32, elongation: f32, seed: f32) -> vec2<f32> {
    let grid = p / cell_size;
    let cell = floor(grid);
    var coverage = 0.0;
    var value = 0.50;
    for (var y = -1; y <= 1; y += 1) {
        for (var x = -1; x <= 1; x += 1) {
            let tile = cell + vec2(f32(x), f32(y));
            let tag = tile + vec2(seed, seed * 0.31);
            let h = stock_hash(tag);
            let offset = vec2(stock_hash(tag + 29.2), stock_hash(tag - 47.4)) * 0.75 + 0.13;
            let chip = stock_rotation(grid - tile - offset, (h - 0.5) * 3.14);
            let w = 0.16 + stock_hash(tag + 20.0) * 0.14;
            let l = elongation * (0.40 + stock_hash(tag + 76.0) * 0.35);
            let outline = max((abs(chip.x) + 0.30 * abs(chip.y)) / l, abs(chip.y) / w);
            let cover = 1.0 - smoothstep(0.83, 1.0, outline);
            let tone = 0.18 + 0.82 * stock_hash(tag - 56.9) - abs(chip.y) * 0.4;
            if cover > coverage {
                coverage = cover;
                value = tone;
            }
        }
    }
    return vec2(coverage, value);
}

fn strand_board(p: vec3<f32>, n: vec3<f32>, skin: bool, esb: bool, footprint: f32) -> vec3<f32> {
    let side = select(p.y, p.x, n.y >= n.x);
    let q = stock_project(vec3(p.xy, p.z * 2.15), n);
    let size = select(19.0, 8.5, esb);
    let elongation = select(1.29, 1.02, esb);
    let face = select(vec3(0.81, 0.60, 0.36), vec3(0.89, 0.76, 0.55), esb);
    if footprint >= size / 2.2 { return face * select(0.76, 0.89, skin); }
    let coarse = chip_field(q, size, elongation, 19.0);
    let fine = chip_field(q + vec2(8.7, 4.3), size * 0.65, elongation, 61.0);
    let chips = mix(mix(0.53, fine.y, fine.x), coarse.y, coarse.x);
    let fiber = stock_noise(q * select(1.16, 1.62, esb));
    let contrast = select(0.56, 0.31, esb) * (1.0 - smoothstep(size / 9.0, size / 2.2, footprint));
    let shade = 0.87 + (chips - 0.45) * contrast + (fiber - 0.5) * 0.07;
    let core_shift = select(0.0, 0.042 * stock_noise(vec2(side / 17.0, p.z / 1.9)), !skin);
    return face * (shade - core_shift - select(0.085, 0.0, skin));
}

fn osb_cut_edge(code: u32, n: vec3<f32>) -> bool {
    return (code & 7u) == 2u && (code & 8u) == 0u && n.z < 0.84;
}

fn compressed_osb(p: vec3<f32>, n: vec3<f32>, footprint: f32) -> vec3<f32> {
    let along = select(p.y, p.x, n.y >= n.x);
    // The compressed cross-section shows fine, low-contrast lines
    // running along the edge and small exposed strand ends.
    let pressed = stock_noise(vec2(along * 0.095, p.z * 1.24));
    let ends = stock_noise(vec2(along * 0.44, p.z * 2.45));
    let detail = 1.0 - smoothstep(0.25, 2.0, footprint);
    let grain = ((pressed - 0.5) * 0.15 + (ends - 0.5) * 0.075) * detail;
    return vec3(0.91, 0.76, 0.54) * (0.95 + grain);
}

fn fiber_board(p: vec3<f32>, n: vec3<f32>, skin: bool, footprint: f32) -> vec3<f32> {
    let q = stock_project(p, n);
    let fiber = stock_noise(q * 2.7);
    let broad = stock_noise(q / 8.0);
    let detail = 1.0 - smoothstep(0.25, 2.0, footprint);
    let fine = select(0.16, 0.06, skin) * (fiber - 0.5) * detail;
    let base = select(vec3(0.62, 0.43, 0.28), vec3(0.72, 0.53, 0.37), skin);
    return base * (0.91 + fine + 0.10 * (broad - 0.5));
}

fn ply_surface(p: vec3<f32>, n: vec3<f32>, skin: bool, footprint: f32) -> vec3<f32> {
    if skin {
        return mix(warm_wood(p, n, footprint), vec3(0.87, 0.72, 0.53), 0.44);
    }
    let pitch = 1.55;
    let layer = p.z / pitch;
    let section = floor(layer);
    let dark = fract(section * 0.5) > 0.25;
    let wood = select(vec3(0.87, 0.71, 0.49), vec3(0.62, 0.43, 0.25), dark);
    if n.z > 0.94 {
        let veneer_xy = select(p.xy, p.yx, dark);
        let veneer = warm_wood(vec3(veneer_xy, p.z), n, footprint);
        return mix(wood * 0.83, veneer, 0.58);
    }
    let seam = min(fract(layer), 1.0 - fract(layer)) * pitch;
    let glue = 1.0 - smoothstep(0.016, 0.12 + footprint * 0.23, seam);
    let detail = 1.0 - smoothstep(0.28, 1.45, footprint);
    let side = select(p.y, p.x, n.y >= n.x);
    let stripe = stock_noise(vec2(side / select(8.0, 26.0, dark), p.z * 1.8));
    let layered = wood * (0.99 - glue * 0.35) * (0.91 + stripe * 0.13);
    return mix(vec3(0.72, 0.55, 0.36), layered, detail);
}

fn metal_mesh(q: vec2<f32>, footprint: f32) -> vec3<f32> {
    let spaced = (fract(q / 9.5 + 0.5) - 0.5) * 9.5;
    let aa = max(0.14, footprint * 0.32);
    let bars = 1.0 - smoothstep(vec2(0.85 - aa), vec2(0.85 + aa), abs(spaced));
    let over = fract((floor(q.x / 9.5 + 0.5) + floor(q.y / 9.5 + 0.5)) * 0.5) < 0.25;
    let cross_light = select(0.69, 0.94, over);
    let light = max(bars.x * cross_light, bars.y * (1.60 - cross_light));
    let recess = vec3(0.19, 0.23, 0.27);
    let wire = vec3(0.83, 0.88, 0.93);
    return mix(recess, wire, light);
}

fn diamond_plate(q: vec2<f32>, footprint: f32) -> vec3<f32> {
    let pitch = 19.0;
    let row = floor(q.y / pitch);
    let offset = fract(row * 0.5) * pitch;
    let xy = vec2(q.x + offset, q.y) / pitch;
    let cell = floor(xy);
    let turn = select(-0.67, 0.67, fract((cell.x + row) * 0.5) < 0.25);
    let p = stock_rotation((fract(xy) - 0.5) * pitch, turn);
    let height = 1.0 - smoothstep(0.72, 1.0 + footprint * 0.18, abs(p.x) / 7.3 + abs(p.y) / 2.5);
    let highlight = 0.84 + clamp(-p.y * 0.12, -0.22, 0.22);
    let brushed = stock_noise(vec2(q.x / 16.0, q.y * 1.6));
    return mix(vec3(0.47, 0.52, 0.58) * (0.91 + brushed * 0.12),
        vec3(0.82, 0.86, 0.91) * highlight, height);
}

fn stock_color(code: u32, p: vec3<f32>, n: vec3<f32>, fp: f32, base: vec3<f32>) -> vec3<f32> {
    let skin = (code & 8u) != 0u;
    var color: vec3<f32>;
    switch code & 7u {
        case 1u: { color = warm_wood(p, n, fp); }
        case 2u: {
            if osb_cut_edge(code, n) {
                color = compressed_osb(p, n, fp);
            } else {
                color = strand_board(p, n, skin, false, fp);
            }
        }
        case 3u: { color = strand_board(p, n, skin, true, fp); }
        case 4u: { color = fiber_board(p, n, skin, fp); }
        case 5u: { color = ply_surface(p, n, skin, fp); }
        case 6u: {
            let grid = metal_mesh(stock_project(p, n), fp);
            color = mix(grid, vec3(0.44, 0.49, 0.55), smoothstep(1.3, 5.0, fp));
        }
        case 7u: {
            let plate = diamond_plate(stock_project(p, n), fp);
            color = mix(plate, vec3(0.55, 0.60, 0.66), smoothstep(2.0, 7.0, fp));
        }
        default: { return base; }
    }
    // The default material color leaves the natural stock tones unchanged.
    // Move each channel partway toward black or white so that even a
    // saturated tint keeps the strand and cut-edge contrast visible.
    let neutral = vec3(150.0, 170.0, 190.0) / 255.0;
    let change = base - neutral;
    let brighten = change >= vec3(0.0);
    let input_range = select(neutral, 1.0 - neutral, brighten);
    let stock_range = select(color, 1.0 - color, brighten);
    return color + 0.62 * (change / input_range) * stock_range;
}
