use super::*;

fn canvas(size: usize) -> Canvas {
    Canvas {
        w: size * SAMPLES,
        h: size * SAMPLES,
        focal: (size * SAMPLES) as f32,
        colour: vec![[0.0; 4]; (size * SAMPLES).pow(2)],
        depth: vec![0.0; (size * SAMPLES).pow(2)],
    }
}

/// A square of half a metre each way, `z` before the camera, that faces it.
fn square(z: f32, flipped: bool) -> Part {
    let corner = |x: f32, y: f32| Corner {
        at: Vec3::new(x, y, z),
        normal: Vec3::Z,
        uv: Vec2::new(x + 0.5, 0.5 - y),
    };
    Part {
        corners: vec![
            corner(-0.5, -0.5),
            corner(0.5, -0.5),
            corner(0.5, 0.5),
            corner(-0.5, 0.5),
        ],
        indices: if flipped {
            vec![0, 2, 1, 0, 3, 2]
        } else {
            vec![0, 1, 2, 0, 2, 3]
        },
        paint: 0,
    }
}

fn paint(tint: [f32; 4], lay: Lay) -> Paint {
    Paint {
        texture: None,
        tint,
        lay,
        lit: false,
        both_sides: false,
        uv: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
    }
}

fn pixel(image: &ImageRgba8, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * image.width + x) * 4) as usize;
    image.pixels[i..i + 4].try_into().unwrap()
}

#[test]
fn what_is_nearer_covers_what_is_behind_it_and_the_rest_is_clear() {
    let mut c = canvas(64);
    let red = paint([1.0, 0.0, 0.0, 1.0], Lay::Solid(0.0));
    let blue = paint([0.0, 0.0, 1.0, 1.0], Lay::Solid(0.0));
    // The red one is drawn first and is nearer; a metre at two metres is half the picture.
    c.part(&square(-2.0, false), &red, None, Mat4::IDENTITY, Vec3::Z);
    c.part(&square(-3.0, false), &blue, None, Mat4::IDENTITY, Vec3::Z);
    let image = c.picture();
    assert_eq!(pixel(&image, 32, 32), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 18, 18), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 12, 32)[3], 0);
}

#[test]
fn a_back_side_is_drawn_only_by_a_material_with_two_sides() {
    let mut paint = paint([1.0; 4], Lay::Solid(0.0));
    for both in [false, true] {
        paint.both_sides = both;
        let mut c = canvas(16);
        c.part(&square(-2.0, true), &paint, None, Mat4::IDENTITY, Vec3::Z);
        assert_eq!(pixel(&c.picture(), 8, 8)[3] > 0, both);
    }
}

#[test]
fn a_texture_is_the_right_way_up_and_its_holes_are_holes() {
    // Two by two: red, green / blue, a hole.
    let texels = Texels::new(&TextureData {
        width: 2,
        height: 2,
        mips: vec![vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 0,
        ]],
        ..TextureData::solid([0; 4])
    });
    let mut c = canvas(64);
    let mask = paint([1.0; 4], Lay::Solid(0.5));
    c.part(
        &square(-2.0, false),
        &mask,
        texels.as_ref(),
        Mat4::IDENTITY,
        Vec3::Z,
    );
    let image = c.picture();
    assert_eq!(pixel(&image, 24, 24), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 40, 24), [0, 255, 0, 255]);
    assert_eq!(pixel(&image, 24, 40), [0, 0, 255, 255]);
    assert_eq!(pixel(&image, 40, 40)[3], 0);
}

#[test]
fn the_level_s_file_says_what_stands_on_the_screen() {
    let nfo = |text: &str| ModelInfo::read(&ss2_vfs::Nfo::parse(text.as_bytes()).unwrap());
    let full = nfo(
        "LEVEL\r\nLOADING_MODEL=\"a/b.mdl\"\r\nMODEL_ANIMATION=\"Guard\"\r\nMODEL_ROTATE=\"Yes\"\r\n\
                    MODEL_DISTANCE=\"0.65\"\r\nMODEL_NAME=\"TTRS:X.Name=A name\"\r\n",
    );
    assert_eq!(
        full,
        Some(ModelInfo {
            path: "a/b.mdl".into(),
            clip: "Guard".into(),
            turns: true,
            distance: 0.65,
            name: "TTRS:X.Name=A name".into(),
        })
    );
    let bare = nfo("LEVEL\r\nLOADING_MODEL=\"a/b.mdl\"\r\nMODEL_ROTATE=\"NO\"\r\n").unwrap();
    assert_eq!((bare.turns, bare.distance), (false, 1.0));
    assert_eq!(nfo("LEVEL\r\nNAME=\"x\"\r\n"), None);
}

/// The light a model outside a level gets: brightest towards the lamp, never black behind it.
#[test]
fn the_lamp_reaches_round_the_model() {
    let (front, side, back) = (light_on(1.0), light_on(0.0), light_on(-1.0));
    assert!((front - 2.0 * 190.0 / 255.0).abs() < 0.01, "{front}");
    assert!(front > side && side > 0.3 && back > 0.25, "{side} {back}");
}
