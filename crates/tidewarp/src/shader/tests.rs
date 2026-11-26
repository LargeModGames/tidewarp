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
fn every_noise_kind_round_trips_through_its_name() {
    for kind in NoiseKind::ALL {
        assert_eq!(NoiseKind::of_name(kind.name()), Some(kind));
        let [w, _, _] = kind.size();
        assert_eq!(w % kind.texels_per_value(), 0);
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
