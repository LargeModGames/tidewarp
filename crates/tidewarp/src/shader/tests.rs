use super::*;

fn validate(wgsl: &str) {
    let module = naga::front::wgsl::parse_str(wgsl)
        .unwrap_or_else(|e| panic!("{}\n{wgsl}", e.emit_to_string(wgsl)));
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(&module)
    .unwrap_or_else(|e| panic!("{}\n{wgsl}", e.emit_to_string(wgsl)));
}

fn source(kind: TextureKind, filter: bool, wrap: bool) -> TextureSource {
    TextureSource { kind, filter, wrap }
}

#[test]
fn text_after_the_last_brace_is_cut() {
    let shader = "shader_body { ret = 0; } // } in a comment\nsigned by someone";
    assert_eq!(until_last_brace(shader), "shader_body { ret = 0; }");
    assert_eq!(until_last_brace("no body"), "no body");
}

#[test]
fn warp_body_becomes_an_entry_with_warp_inputs() {
    let wrapped = wrap(
        Stage::Warp,
        "sampler sampler_x;\nshader_body\n{\n ret *= 2;\n}",
    )
    .unwrap();
    assert_eq!(
        wrapped,
        "sampler sampler_x;\nvoid _tidewarp_body(float2 uv, float2 uv_orig, float rad, float ang, \
         out float3 ret)\n{ ret = 0;\n ret *= 2;\n}\n\
         float4 shader_body(float2 uv : TEXCOORD0, float2 uv_orig : TEXCOORD1, \
         float rad : TEXCOORD2, float ang : TEXCOORD3) : COLOR0 { float3 ret; \
         _tidewarp_body(uv, uv_orig, rad, ang, ret); return float4(ret, 1); }\n"
    );
}

#[test]
fn comp_entry_also_takes_hue_shader() {
    let wrapped = wrap(Stage::Comp, "shader_body { ret = hue_shader; }").unwrap();
    assert!(wrapped.contains("float ang, float3 hue_shader, out float3 ret)"));
    assert!(wrapped.contains("{ ret = 0; ret = hue_shader; }\n"));
    assert!(wrapped.contains("float3 hue_shader : TEXCOORD4) : COLOR0"));
}

#[test]
fn shader_body_in_a_comment_is_not_the_body() {
    let wrapped = wrap(Stage::Warp, "// shader_body here\nshader_body { }").unwrap();
    assert!(wrapped.starts_with("// shader_body here\nvoid _tidewarp_body("));
}

#[test]
fn the_entry_writes_a_four_component_colour_at_location_0() {
    for stage in [Stage::Warp, Stage::Comp] {
        let translated = translate(stage, "shader_body { ret = uv.xyx; }").unwrap();
        validate(&translated.wgsl);
        let output = translated
            .reflection
            .outputs
            .iter()
            .find(|o| o.location == Some(0))
            .expect("an output at location 0");
        assert_eq!(output.wgsl_type, "vec4<f32>");
    }
}

#[test]
fn an_early_return_in_the_body_still_writes_ret() {
    let translated = translate(
        Stage::Warp,
        "shader_body { ret = 1; if (uv.x > 0.5) return; ret = 0.5; }",
    )
    .unwrap();
    validate(&translated.wgsl);
}

#[test]
fn a_loop_that_never_ends_stops_when_the_loop_budget_is_spent() {
    let translated = translate(
        Stage::Warp,
        "shader_body { float i = 0; while (i < 1) { i = i * 1; } for (;;) { ret += 0.1; } }",
    )
    .unwrap();
    validate(&translated.wgsl);
    let wgsl = &translated.wgsl;
    assert!(wgsl.contains(&format!("= {LOOP_LIMIT}u;")), "{wgsl}");
    assert_eq!(wgsl.matches("== 0u { break; }").count(), 2, "{wgsl}");
}

#[test]
fn a_shader_without_shader_body_is_an_error() {
    assert!(translate(Stage::Warp, "float4 main() : COLOR { return 0; }").is_err());
    assert!(translate(Stage::Warp, "shader_body ret = 0;").is_err());
    assert!(translate(Stage::Comp, "").is_err());
}

#[test]
fn a_type_error_reports_its_diagnostic() {
    let error = translate(Stage::Warp, "shader_body { ret = undefined_name; }").unwrap_err();
    assert!(error.0.contains("undefined_name"), "{error}");
}

#[test]
fn predeclared_names_are_unique_and_parse() {
    let decls = predeclared();
    let names: std::collections::HashSet<&str> = decls.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names.len(), decls.len(), "a name is declared twice");
    for name in [
        "time",
        "_qh",
        "rot_rand4",
        "sampler_pc_main",
        "texsize_noisevol_hq",
        "GetBlur3",
        "get_fft",
        "get_fft_hz",
    ] {
        assert!(names.contains(name), "{name} is missing");
    }
    for (name, decl) in decls {
        let parsed = wgslift::syntax::parse(name, decl, Default::default());
        assert!(!parsed.has_errors(), "{name}: {:?}", parsed.diagnostics);
    }
    let time = &decls.iter().find(|(n, _)| n == "time").unwrap().1;
    assert_eq!(time, "uniform float time;");
}

#[test]
fn q_macros_name_the_components_of_the_q_vectors() {
    let lines: Vec<&str> = PRELUDE.lines().map(str::trim_end).collect();
    assert!(lines.contains(&"#define q1 _qa.x"));
    assert!(lines.contains(&"#define q32 _qh.w"));
}

#[test]
fn sampler_prefixes_set_filter_and_wrap() {
    let cases = [
        ("sampler_main", source(TextureKind::Main, true, true)),
        ("sampler_fw_main", source(TextureKind::Main, true, true)),
        ("sampler_fc_main", source(TextureKind::Main, true, false)),
        ("sampler_pw_main", source(TextureKind::Main, false, true)),
        ("sampler_PC_Main", source(TextureKind::Main, false, false)),
        ("sampler_blur2", source(TextureKind::Blur(2), true, true)),
        (
            "sampler_pc_noise_lq_lite",
            source(TextureKind::Noise(NoiseKind::LqLite), false, false),
        ),
        (
            "sampler_noisevol_hq",
            source(TextureKind::Noise(NoiseKind::VolHq), true, true),
        ),
        (
            "sampler_fc_Billy",
            source(TextureKind::User("billy".to_string()), true, false),
        ),
        (
            "sampler_rand02_smalltiled",
            source(
                TextureKind::User("rand02_smalltiled".to_string()),
                true,
                true,
            ),
        ),
    ];
    for (name, expected) in cases {
        assert_eq!(TextureSource::of_sampler(name), expected, "{name}");
    }
}

#[test]
fn get_fft_and_get_fft_hz_sample_the_spectrum_with_filter_and_clamp() {
    let text = "shader_body {\n\
                float pos = uv.x;\n\
                ret = get_fft(pos) + get_fft(0.1) * get_fft_hz(440.0);\n\
                }";
    for stage in [Stage::Warp, Stage::Comp] {
        let translated = translate(stage, text).unwrap();
        validate(&translated.wgsl);
        assert_eq!(
            translated.textures,
            vec![source(TextureKind::Spectrum, true, false)]
        );
    }
}

#[test]
fn get_fft_spans_every_spectrum_bin() {
    let bins = crate::audio::FFT_BINS;
    let mapping = format!("* {}.0 + 0.5) / {bins}.0", bins - 1);
    assert!(include_str!("predeclare.hlsl").contains(&mapping));
}

#[test]
fn get_fft_hz_uses_the_spectrum_frequency_range() {
    let (low, high) = (crate::audio::FFT_LOW_HZ, crate::audio::FFT_HIGH_HZ);
    let mapping = format!(
        "log(max(freq, {low:.1}) / {low:.1}) / log({:.1})",
        high / low
    );
    assert!(
        include_str!("predeclare.hlsl").contains(&mapping),
        "{mapping}"
    );
}

#[test]
fn a_shader_without_get_fft_binds_no_spectrum() {
    let translated = translate(Stage::Comp, "shader_body { ret = GetPixel(uv); }").unwrap();
    assert!(
        translated
            .textures
            .iter()
            .all(|t| t.kind != TextureKind::Spectrum)
    );
}

#[test]
fn every_noise_kind_round_trips_through_its_name() {
    for kind in NoiseKind::ALL {
        assert_eq!(NoiseKind::of_name(kind.name()), Some(kind));
    }
}

#[test]
fn a_warp_shader_translates_to_valid_wgsl_with_its_textures() {
    let text = "sampler sampler_pc_clouds;\nfloat4 texsize_clouds;\nshader_body {\n\
                ret = tex2D(sampler_main, uv).xyz * q1;\n\
                ret += (GetBlur1(uv_orig) - blur1_min) * 2;\n\
                ret += tex2D(sampler_pc_clouds, uv * texsize_clouds.zw).xyz;\n\
                ret += tex3D(sampler_noisevol_hq, float3(uv, time)).x * rad;\n\
                ret = mul(float4(ret, 1), rot_d1);\n\
                }\nsigned by someone";
    let translated = translate(Stage::Warp, text).unwrap();
    validate(&translated.wgsl);
    assert_eq!(
        translated.textures.len(),
        translated.reflection.textures.len()
    );
    let kinds: Vec<&TextureKind> = translated.textures.iter().map(|t| &t.kind).collect();
    for kind in [
        TextureKind::Main,
        TextureKind::Blur(1),
        TextureKind::User("clouds".to_string()),
        TextureKind::Noise(NoiseKind::VolHq),
    ] {
        assert!(kinds.contains(&&kind), "{kind:?} is missing from {kinds:?}");
    }
    let members: Vec<&str> = translated
        .reflection
        .uniform_buffer
        .as_ref()
        .unwrap()
        .members
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    for name in [
        "_qa",
        "blur1_min",
        "blur1_max",
        "texsize_clouds",
        "time",
        "rot_d1",
    ] {
        assert!(
            members.contains(&name),
            "{name} is missing from {members:?}"
        );
    }
}

#[test]
fn a_comp_shader_reads_hue_shader_and_uv_orig() {
    let text = "shader_body { ret = tex2D(sampler_fc_main, uv_orig).xyz * hue_shader + lum(GetPixel(uv)); }";
    let translated = translate(Stage::Comp, text).unwrap();
    validate(&translated.wgsl);
    let pairs: Vec<(&str, &TextureSource)> = translated
        .reflection
        .textures
        .iter()
        .map(|t| t.name.as_str())
        .zip(&translated.textures)
        .collect();
    assert_eq!(
        pairs,
        [
            ("sampler_main", &source(TextureKind::Main, true, true)),
            ("sampler_fc_main", &source(TextureKind::Main, true, false)),
        ]
    );
}

fn read_f32(bytes: &[u8], at: u32) -> f32 {
    let at = at as usize;
    f32::from_ne_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[test]
fn uniforms_land_at_their_reflected_offsets() {
    let text = "float4 texsize_Clouds;\nfloat mystery;\nshader_body {\n\
                ret = float3(time, q6, blur2_max) + texsize_Clouds.xyz + texsize_noise_mq.xyz;\n\
                ret += mul(float4(ret, 1), rot_vf3) + mystery;\n}";
    let translated = translate(Stage::Warp, text).unwrap();
    let buffer = translated.reflection.uniform_buffer.unwrap();
    let mut values = FrameValues {
        time: 2.5,
        blur_max: [0.0, 0.75, 0.0],
        ..FrameValues::default()
    };
    values.q[5] = 6.0;
    values.rot[14] = [
        [1.0, 2.0, 3.0],
        [4.0, 5.0, 6.0],
        [7.0, 8.0, 9.0],
        [0.1, 0.2, 0.3],
    ];
    let size = |name: &str| {
        assert_eq!(name, "clouds");
        [200.0, 50.0]
    };
    let mut out = vec![0xff; 3];
    write_uniforms(&buffer, &values, &size, &mut out);
    assert_eq!(out.len(), buffer.size as usize);
    let member = |name: &str| buffer.members.iter().find(|m| m.name == name).unwrap();
    assert_eq!(read_f32(&out, member("time").offset), 2.5);
    assert_eq!(read_f32(&out, member("blur2_max").offset), 0.75);
    let qb = member("_qb").offset;
    assert_eq!(read_f32(&out, qb + 4), 6.0);
    assert_eq!(read_f32(&out, qb), 0.0);
    let clouds = member("texsize_Clouds").offset;
    let got: Vec<f32> = (0..4).map(|i| read_f32(&out, clouds + i * 4)).collect();
    assert_eq!(got, [200.0, 50.0, 0.005, 0.02]);
    assert_eq!(read_f32(&out, member("texsize_noise_mq").offset), 256.0);
    assert_eq!(read_f32(&out, member("mystery").offset), 0.0);
    let rot = member("rot_vf3");
    assert_eq!((rot.wgsl_type.as_str(), rot.size), ("mat4x3<f32>", 64));
    for (r, row) in values.rot[14].iter().enumerate() {
        let column = rot.offset + r as u32 * 16;
        for (c, v) in row.iter().enumerate() {
            assert_eq!(read_f32(&out, column + c as u32 * 4), *v);
        }
        assert_eq!(read_f32(&out, column + 12), 0.0, "padding");
    }
}

#[test]
fn the_shader_clock_is_deterministic_for_a_seed() {
    let run = |seed| {
        let mut clock = ShaderClock::new(seed);
        let mut values = FrameValues::default();
        clock.fill(12.5, 300, &mut values);
        values
    };
    assert_eq!(run(7), run(7));
    assert_ne!(run(7).rand_preset, run(8).rand_preset);
    assert_ne!(run(7).rot, run(8).rot);
}

#[test]
fn rand_frame_changes_each_frame_and_rand_preset_does_not() {
    let mut clock = ShaderClock::new(3);
    let (mut a, mut b) = (FrameValues::default(), FrameValues::default());
    clock.fill(1.0, 10, &mut a);
    clock.fill(1.0 + 1.0 / 60.0, 11, &mut b);
    assert_eq!(a.rand_preset, b.rand_preset);
    assert_ne!(a.rand_frame, b.rand_frame);
    assert_ne!(a.rot[20], b.rot[20]);
    assert_eq!(a.rot[..4], b.rot[..4]);
    for v in a.rand_frame.iter().chain(&a.rand_preset) {
        assert!((0.0..1.0).contains(v), "{v}");
    }
}

#[test]
fn every_rotation_is_orthonormal_with_a_small_translation() {
    let mut clock = ShaderClock::new(42);
    let mut values = FrameValues::default();
    for (time, frame) in [(0.0, 0), (9.75, 585), (9_999.0, 600_000)] {
        clock.fill(time, frame, &mut values);
        for m in &values.rot {
            for i in 0..3 {
                for j in 0..3 {
                    let dot: f32 = (0..3).map(|k| m[i][k] * m[j][k]).sum();
                    let expected = if i == j { 1.0 } else { 0.0 };
                    assert!((dot - expected).abs() < 1e-5, "{m:?}");
                }
            }
            assert!(m[3].iter().all(|t| t.abs() < 1.0), "{m:?}");
        }
    }
}

#[test]
fn turning_matrices_move_smoothly_and_faster_by_family() {
    let mut clock = ShaderClock::new(5);
    let (mut a, mut b) = (FrameValues::default(), FrameValues::default());
    clock.fill(100.0, 6000, &mut a);
    clock.fill(100.0 + 1.0 / 60.0, 6001, &mut b);
    let change = |i: usize| -> f32 {
        (0..4)
            .flat_map(|r| (0..3).map(move |c| (r, c)))
            .map(|(r, c)| (a.rot[i][r][c] - b.rot[i][r][c]).abs())
            .fold(0.0, f32::max)
    };
    let family = |f: usize| (0..4).map(|n| change(4 + f * 4 + n)).fold(0.0, f32::max);
    let steps: Vec<f32> = (0..4).map(family).collect();
    assert!(steps[3] < 0.3, "{steps:?}");
    assert!(steps.windows(2).all(|w| w[0] < w[1]), "{steps:?}");
}

#[test]
fn roam_values_match_milkdrop_2_samples() {
    // Read from MilkDrop 2 screenshots at shader time 5.69 s.
    let mut clock = ShaderClock::new(1);
    let mut values = FrameValues::default();
    clock.fill(5.69, 341, &mut values);
    let close = |a: [f32; 4], b: [f32; 2]| (a[0] - b[0]).abs() < 0.04 && (a[1] - b[1]).abs() < 0.04;
    assert!(
        close(values.roam_sin, [0.537, 0.016]),
        "{:?}",
        values.roam_sin
    );
    assert!(
        close(values.roam_cos, [0.000, 0.620]),
        "{:?}",
        values.roam_cos
    );
    assert!(
        close(values.slow_roam_sin, [0.702, 0.098]),
        "{:?}",
        values.slow_roam_sin
    );
}
