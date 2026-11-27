use super::*;

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[test]
fn new_accepts_four_bytes_per_pixel() {
    let image = TextureImage::new(2, 3, vec![7; 24]).unwrap();
    assert_eq!((image.width, image.height, image.rgba.len()), (2, 3, 24));
}

#[test]
fn new_refuses_a_wrong_byte_count_and_sides_out_of_range() {
    for (w, h, len) in [
        (2, 3, 23),
        (0, 3, 0),
        (2, 0, 0),
        (MAX_SIDE + 1, 1, (MAX_SIDE + 1) * 4),
    ] {
        let len = len as usize;
        assert!(
            matches!(
                TextureImage::new(w, h, vec![0; len]),
                Err(Error::Texture(_))
            ),
            "{w}x{h} with {len} bytes"
        );
    }
}

#[test]
fn sampled_lists_disk_textures_without_filter_prefixes_or_built_in_samplers() {
    let warp = "sampler sampler_fw_Worms; shader_body { ret = tex2D(sampler_main, uv).xyz \
                + tex2D(sampler_worms, uv).xyz + tex2D(sampler_noise_lq, uv).xyz; }";
    let comp = "sampler sampler_pc_clouds = sampler_state { };\n\
                // tex2D(sampler_commented, uv)\n/* sampler_also_commented */\n\
                shader_body { ret = tex2D(sampler_pc_clouds, uv).xyz * GetBlur1(uv) \
                * tex3D(sampler_noisevol_hq, uv.xyy).x * tex2D(sampler_rand03_small, uv).x; }";
    assert_eq!(
        sampled(&[warp, comp]),
        strings(&["worms", "clouds", "rand03_small"])
    );
}

#[test]
fn rand_prefix_reads_rand00_to_rand15_with_an_optional_prefix() {
    assert_eq!(rand_prefix("rand00"), Some(""));
    assert_eq!(rand_prefix("rand15_smalltiled"), Some("smalltiled"));
    assert_eq!(rand_prefix("rand16"), None);
    assert_eq!(rand_prefix("random"), None);
    assert_eq!(rand_prefix("rand0"), None);
    assert_eq!(rand_prefix("rand01x"), None);
}

#[test]
fn named_samplers_pick_themselves_and_rand_samplers_pick_an_offered_name() {
    let offered = strings(&["clouds", "lichen", "worms"]);
    let picks = pick(&strings(&["worms", "rand00"]), &offered, 1);
    assert_eq!(picks[1], ("worms".to_string(), Some("worms".to_string())));
    assert_eq!(picks[0].0, "rand00");
    assert!(offered.contains(picks[0].1.as_ref().unwrap()));
}

#[test]
fn a_rand_prefix_picks_only_names_that_start_with_it() {
    let offered = strings(&["clouds", "smalltiled_meat", "smalltiled_nebula", "worms"]);
    for seed in 0..20 {
        let picks = pick(&strings(&["rand00_smalltiled"]), &offered, seed);
        assert!(picks[0].1.as_ref().unwrap().starts_with("smalltiled"));
    }
}

#[test]
fn different_rand_numbers_pick_different_names_while_enough_are_left() {
    let offered = strings(&["a", "b", "c"]);
    let samplers = strings(&["rand00", "rand01", "rand02"]);
    for seed in 0..20 {
        let mut names: Vec<String> = pick(&samplers, &offered, seed)
            .into_iter()
            .filter_map(|(_, n)| n)
            .collect();
        names.sort();
        assert_eq!(names, offered, "seed {seed}");
    }
    let picks = pick(&samplers, &strings(&["only"]), 3);
    assert!(picks.iter().all(|(_, n)| n.as_deref() == Some("only")));
}

#[test]
fn a_rand_sampler_without_a_candidate_keeps_the_stand_in() {
    assert_eq!(pick(&strings(&["rand00"]), &[], 0)[0].1, None);
    let offered = strings(&["clouds"]);
    assert_eq!(pick(&strings(&["rand01_tiled"]), &offered, 0)[0].1, None);
}

#[test]
fn the_same_seed_picks_the_same_names() {
    let offered: Vec<String> = (0..50).map(|i| format!("t{i}")).collect();
    let samplers = strings(&["rand00", "rand01"]);
    assert_eq!(pick(&samplers, &offered, 9), pick(&samplers, &offered, 9));
}

#[test]
fn seeds_that_differ_in_the_lowest_bit_pick_differently() {
    let offered: Vec<String> = (0..50).map(|i| format!("t{i}")).collect();
    let samplers = strings(&["rand00", "rand01"]);
    assert_ne!(pick(&samplers, &offered, 8), pick(&samplers, &offered, 9));
}

#[cfg(feature = "textures")]
fn encoded(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([(x * 40) as u8, (y * 40) as u8, 200, 255])
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .to_rgb8()
        .write_to(&mut bytes, format)
        .unwrap();
    bytes.into_inner()
}

#[cfg(feature = "textures")]
#[test]
fn decode_reads_png_jpeg_and_tga() {
    for format in [
        image::ImageFormat::Png,
        image::ImageFormat::Jpeg,
        image::ImageFormat::Tga,
    ] {
        let image = TextureImage::decode(&encoded(format, 5, 3)).unwrap();
        assert_eq!((image.width, image.height), (5, 3), "{format:?}");
        assert_eq!(image.rgba.len(), 5 * 3 * 4);
        assert!(image.rgba.chunks(4).all(|p| p[3] == 255), "{format:?}");
        assert!(
            image.rgba[2].abs_diff(200) < 8,
            "{format:?}: {:?}",
            &image.rgba[..4]
        );
    }
}

#[cfg(feature = "textures")]
#[test]
fn decode_refuses_an_image_wider_than_max_side_and_bytes_that_are_no_image() {
    let wide = encoded(image::ImageFormat::Png, MAX_SIDE + 1, 1);
    assert!(matches!(
        TextureImage::decode(&wide),
        Err(Error::Texture(_))
    ));
    assert!(matches!(
        TextureImage::decode(b"not an image"),
        Err(Error::Texture(_))
    ));
}

const TEXTURED: &str = "[preset00]\n\
    warp_1=`shader_body { ret = tex2D(sampler_main, uv).xyz + tex2D(sampler_worms, uv).xyz; }\n\
    comp_1=`shader_body { ret = tex2D(sampler_fc_Clouds, uv).xyz + tex2D(sampler_rand00, uv).xyz\n\
    comp_2=` + tex2D(sampler_rand01_tiled, uv).xyz; }\n";

fn cpu_engine() -> crate::Engine {
    crate::Engine::new(crate::Config {
        width: 16,
        height: 16,
        allow_shader_presets: true,
        ..crate::Config::default()
    })
}

fn offer(engine: &mut crate::Engine) {
    engine.set_texture_names(strings(&["Clouds", "lichen", "TILED_a", "tiled_b"]));
}

#[test]
fn textures_needed_lists_named_and_random_textures() {
    let mut engine = cpu_engine();
    offer(&mut engine);
    let id = engine.load_preset(TEXTURED).unwrap();
    let needed = engine.textures_needed(id);
    assert!(needed.starts_with(&strings(&["clouds"])), "{needed:?}");
    assert!(needed.contains(&"worms".to_string()), "{needed:?}");
    assert!(needed.iter().any(|n| n.starts_with("tiled_")), "{needed:?}");
    assert!(needed.len() >= 3 && needed.len() <= 4, "{needed:?}");
    assert_eq!(engine.textures_needed(id), needed);
}

#[test]
fn textures_needed_is_empty_for_an_unknown_id() {
    let mut engine = cpu_engine();
    let id = engine.load_preset(TEXTURED).unwrap();
    engine.unload_preset(id).unwrap();
    assert!(engine.textures_needed(id).is_empty());
}

#[test]
fn random_samplers_of_a_preset_loaded_before_any_names_keep_the_stand_in() {
    let mut engine = cpu_engine();
    let id = engine.load_preset(TEXTURED).unwrap();
    offer(&mut engine);
    assert_eq!(engine.textures_needed(id), strings(&["clouds", "worms"]));
}

#[cfg(feature = "gpu")]
fn gpu_engine() -> Option<crate::Engine> {
    match crate::Engine::with_gpu(crate::Config {
        width: 16,
        height: 16,
        ..crate::Config::default()
    }) {
        Ok(engine) => Some(engine),
        Err(e) => {
            eprintln!("skipping: no GPU adapter ({e})");
            None
        }
    }
}

#[cfg(feature = "gpu")]
#[test]
fn a_gpu_engine_reads_the_samplers_after_the_preprocessor() {
    let Some(mut engine) = gpu_engine() else {
        return;
    };
    let preset = "[preset00]\n\
        warp_1=`#define sampler_pic sampler_cells\n\
        warp_2=`sampler2D sampler_pic;\n\
        warp_3=`shader_body { ret = tex2D(sampler_pic, uv).xyz; }\n";
    let id = engine.load_preset(preset).unwrap();
    assert_eq!(engine.textures_needed(id), strings(&["cells"]));
    let mut cpu = cpu_engine();
    let id = cpu.load_preset(preset).unwrap();
    assert_eq!(cpu.textures_needed(id), strings(&["cells", "pic"]));
}

#[cfg(feature = "gpu")]
#[test]
fn the_built_in_sampler_names_are_the_ones_the_shader_translator_knows() {
    let body: String = BUILT_IN
        .iter()
        .map(|name| match *name {
            "tidewarp_fft" => "ret += get_fft(0.5);".to_string(),
            vol if vol.starts_with("noisevol") => {
                format!("ret += tex3D(sampler_{vol}, uv.xyx).xyz;")
            }
            flat => format!("ret += tex2D(sampler_{flat}, uv).xyz;"),
        })
        .collect();
    let shader = format!("shader_body {{ {body} }}");
    let translated = crate::shader::translate(crate::shader::Stage::Comp, &shader).unwrap();
    assert_eq!(translated.textures.len(), BUILT_IN.len());
    assert!(
        translated
            .textures
            .iter()
            .all(|t| !matches!(t.kind, crate::shader::TextureKind::User(_)))
    );
    assert!(sampled(&[&shader]).is_empty());
}

fn solid(width: u32, height: u32, color: [u8; 3]) -> TextureImage {
    let pixel = [color[0], color[1], color[2], 255];
    TextureImage::new(width, height, pixel.repeat((width * height) as usize)).unwrap()
}

#[test]
fn added_textures_leave_textures_needed_and_removed_ones_come_back() {
    let mut engine = cpu_engine();
    let id = engine.load_preset(TEXTURED).unwrap();
    engine.add_texture("WORMS", solid(2, 2, [1, 2, 3])).unwrap();
    assert_eq!(engine.textures_needed(id), strings(&["clouds"]));
    assert!(engine.remove_texture("worms"));
    assert!(!engine.remove_texture("worms"));
    assert_eq!(engine.textures_needed(id), strings(&["clouds", "worms"]));
}

#[test]
fn add_texture_refuses_an_image_whose_size_no_longer_matches_its_bytes() {
    let mut image = solid(2, 2, [0; 3]);
    image.width = 3;
    assert!(matches!(
        cpu_engine().add_texture("clouds", image),
        Err(Error::Texture(_))
    ));
}

/// The centre pixel after a few frames of a preset that declares `sampler_clouds` and
/// `texsize_clouds` and runs `comp`.
#[cfg(feature = "gpu")]
fn centre(engine: &mut crate::Engine, comp: &str) -> [u8; 3] {
    let id = engine
        .load_preset(&format!(
            "[preset00]\ncomp_1=`sampler sampler_clouds; float4 texsize_clouds; shader_body {{ {comp} }}\n"
        ))
        .unwrap();
    switch_and_render(engine, id)
}

#[cfg(feature = "gpu")]
fn switch_and_render(engine: &mut crate::Engine, id: crate::PresetId) -> [u8; 3] {
    engine.switch_to(id, crate::Transition::Cut).unwrap();
    render(engine)
}

#[cfg(feature = "gpu")]
fn render(engine: &mut crate::Engine) -> [u8; 3] {
    let mut rgba = vec![0u8; 16 * 16 * 4];
    for frame in 0..3 {
        engine
            .render_into(f64::from(frame) / 30.0, &mut rgba, 16 * 4)
            .unwrap();
    }
    let at = (8 * 16 + 8) * 4;
    [rgba[at], rgba[at + 1], rgba[at + 2]]
}

#[cfg(feature = "gpu")]
fn near(pixel: [u8; 3], expected: [u8; 3]) -> bool {
    pixel.iter().zip(expected).all(|(p, e)| p.abs_diff(e) <= 2)
}

#[cfg(feature = "gpu")]
const CLOUDS: &str = "ret = tex2D(sampler_clouds, uv).xyz;";

#[cfg(feature = "gpu")]
#[test]
fn an_added_texture_is_sampled_by_name_and_a_missing_one_is_grey() {
    let Some(mut engine) = gpu_engine() else {
        return;
    };
    let grey = centre(&mut engine, CLOUDS);
    assert!(near(grey, [128; 3]), "{grey:?}");
    engine
        .add_texture("Clouds", solid(4, 4, [255, 0, 0]))
        .unwrap();
    let red = centre(&mut engine, CLOUDS);
    assert!(near(red, [255, 0, 0]), "{red:?}");
}

#[cfg(feature = "gpu")]
#[test]
fn texsize_reports_the_size_of_the_bound_texture() {
    let Some(mut engine) = gpu_engine() else {
        return;
    };
    engine
        .add_texture("clouds", solid(200, 100, [0; 3]))
        .unwrap();
    let comp = "ret = float3(texsize_clouds.x, texsize_clouds.y, texsize_clouds.z * 10200) / 255 \
                + tex2D(sampler_clouds, uv).xyz;";
    let pixel = centre(&mut engine, comp);
    assert!(near(pixel, [200, 100, 51]), "{pixel:?}");
}

#[cfg(feature = "gpu")]
#[test]
fn a_random_sampler_renders_the_offered_texture_that_textures_needed_named() {
    let Some(mut engine) = gpu_engine() else {
        return;
    };
    engine.set_texture_names(strings(&["blue", "green"]));
    let id = engine
        .load_preset("[preset00]\ncomp_1=`sampler sampler_rand00; shader_body { ret = tex2D(sampler_rand00, uv).xyz; }\n")
        .unwrap();
    let needed = engine.textures_needed(id);
    assert!(needed == ["blue"] || needed == ["green"], "{needed:?}");
    engine
        .add_texture("blue", solid(2, 2, [0, 0, 255]))
        .unwrap();
    engine
        .add_texture("green", solid(2, 2, [0, 255, 0]))
        .unwrap();
    let expected = if needed == ["blue"] {
        [0, 0, 255]
    } else {
        [0, 255, 0]
    };
    let pixel = switch_and_render(&mut engine, id);
    assert!(near(pixel, expected), "{pixel:?} for {needed:?}");
}

#[cfg(feature = "gpu")]
#[test]
fn a_running_preset_keeps_a_removed_texture_and_the_next_one_samples_grey() {
    let Some(mut engine) = gpu_engine() else {
        return;
    };
    engine
        .add_texture("clouds", solid(4, 4, [255, 0, 0]))
        .unwrap();
    assert!(near(centre(&mut engine, CLOUDS), [255, 0, 0]));
    assert!(engine.remove_texture("clouds"));
    let kept = render(&mut engine);
    assert!(near(kept, [255, 0, 0]), "{kept:?}");
    let grey = centre(&mut engine, CLOUDS);
    assert!(near(grey, [128; 3]), "{grey:?}");
}

#[cfg(feature = "gpu")]
#[test]
fn a_texture_sampled_in_3d_keeps_the_grey_stand_in() {
    let Some(mut engine) = gpu_engine() else {
        return;
    };
    let id = engine
        .load_preset(
            "[preset00]\ncomp_1=`sampler sampler_clouds; \
             shader_body { ret = tex3D(sampler_clouds, float3(uv, 0.5)).xyz; }\n",
        )
        .unwrap();
    assert!(engine.textures_needed(id).is_empty());
    engine
        .add_texture("clouds", solid(4, 4, [255, 0, 0]))
        .unwrap();
    let pixel = switch_and_render(&mut engine, id);
    assert!(near(pixel, [128; 3]), "{pixel:?}");
}
