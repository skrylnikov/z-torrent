// Cross-built previews only. Native Windows builds use GPUI's offline fxc compiler.
fn compile_shader(name: &str) -> anyhow::Result<Vec<u8>> {
    use windows::{Win32::Graphics::Direct3D::Fxc::D3DCompile, core::PCSTR};
    const SOURCE: &[u8] = include_bytes!("shaders.hlsl");
    let (module, stage) = name.rsplit_once('_').unwrap();
    let (suffix, profile) = match stage {
        "vs" => ("vertex", c"vs_4_1"),
        "ps" => ("fragment", c"ps_4_1"),
        _ => anyhow::bail!("Unknown shader {name}"),
    };
    let entry = std::ffi::CString::new(format!("{module}_{suffix}"))?;
    let (mut output, mut errors) = (None, None);
    // The source and C strings live through the synchronous call. Copy the
    // output while its owning COM blob is still alive.
    unsafe {
        let result = D3DCompile(
            SOURCE.as_ptr().cast(),
            SOURCE.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr().cast()),
            PCSTR(profile.as_ptr().cast()),
            0,
            0,
            &mut output,
            Some(&mut errors),
        );
        if let Err(error) = result {
            if let Some(blob) = errors {
                let text = std::slice::from_raw_parts(
                    blob.GetBufferPointer().cast(),
                    blob.GetBufferSize(),
                );
                anyhow::bail!("Shader {name}: {}", String::from_utf8_lossy(text));
            }
            anyhow::bail!("Shader {name}: {error}");
        }
        let blob = output.ok_or_else(|| anyhow::anyhow!("Empty shader {name}"))?;
        Ok(
            std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize())
                .to_vec(),
        )
    }
}

macro_rules! compiled_shader {
    ($name:literal) => {{
        static CODE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        if CODE.get().is_none() {
            let _ = CODE.set(compile_shader($name)?);
        }
        CODE.get().unwrap().as_slice()
    }};
}
