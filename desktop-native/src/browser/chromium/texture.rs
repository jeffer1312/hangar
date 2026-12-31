//! O quadro do assistente próprio que já está na placa de vídeo: a página o desenhou numa textura de outro processo
//! (`assistant-browser/main.cjs`), e aqui ele passa para uma do app.
use std::{sync::{Mutex, PoisonError, mpsc}, time::{Duration, Instant}};

use gpui_renderer_wgpu::wgpu;
use serde_json::Value;

const COPY_WAIT: Duration = Duration::from_secs(2);

/// Se a placa do app recebe textura de outro processo. Sem janela aberta ainda não se sabe, e a primeira textura dirá.
pub fn supported() -> bool {
    let Some((device, _)) = gpui_renderer_wgpu::WgpuContext::shared_device() else { return true };
    // SAFETY: só lê a lista de extensões, sem guardar nem destruir nada do device.
    let Some(hal) = (unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }) else { return false };
    let enabled = hal.enabled_device_extensions();
    [c"VK_EXT_external_memory_dma_buf", c"VK_EXT_image_drm_format_modifier"].iter().all(|name| enabled.contains(name))
}

/// A página vem com a cor multiplicada pela transparência, e a GPUI a quer inteira.
const UNPREMULTIPLY: &str = "
@group(0) @binding(0) var page: texture_2d<f32>;
@vertex fn whole(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u) * 4. - 1., f32(i >> 1u) * 4. - 1., 0., 1.);
}
@fragment fn plain(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let color = textureLoad(page, vec2<u32>(at.xy), 0);
    return vec4<f32>(color.rgb / max(color.a, 1. / 255.), color.a);
}";

/// Espera a página terminar de desenhar na textura: o Vulkan não faz isso sozinho.
fn drawn(texture: &std::os::fd::OwnedFd) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let until = Instant::now() + COPY_WAIT;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let mut busy = libc::pollfd { fd: texture.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: um descritor vivo, e o tamanho é o da lista.
        match unsafe { libc::poll(&mut busy, 1, left.as_millis() as i32) } {
            0 => return Err("a página não terminou de desenhar a textura".into()),
            n if n > 0 && busy.revents & libc::POLLIN != 0 => return Ok(()),
            n if n > 0 => return Err(format!("esperar a textura: revents {}", busy.revents)),
            _ => {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::Interrupted { return Err(format!("esperar a textura: {error}")); }
            }
        }
    }
}

/// Passa a textura de outro processo (`spec`, de `assistant-browser/main.cjs`) para uma do app, em `reuse` se ainda couber. Volta
/// só com a passagem terminada: depois disso a página desenha de novo na dela.
pub fn unpremultiplied(spec: &Value, reuse: Option<(wgpu::Device, wgpu::Texture)>) -> Result<(wgpu::Device, wgpu::Texture), String> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    static PIPELINE: Mutex<Option<(wgpu::Device, wgpu::RenderPipeline)>> = Mutex::new(None);
    let number = |key: &str| spec[key].as_u64().ok_or_else(|| format!("textura sem {key}"));
    let small = |key: &str| number(key).and_then(|n| i32::try_from(n).map_err(|e| format!("{key}: {e}")));
    let modifier: u64 = spec["modifier"].as_str().and_then(|m| m.parse().ok()).ok_or("textura sem modifier")?;
    let format = match spec["format"].as_str() {
        Some("bgra") => wgpu::TextureFormat::Bgra8Unorm,
        Some("rgba") => wgpu::TextureFormat::Rgba8Unorm,
        other => return Err(format!("formato de textura {other:?}")),
    };
    let owned = |fd: libc::c_long, what: &str| if fd < 0 { Err(format!("{what}: {}", std::io::Error::last_os_error())) } else {
        // SAFETY: o descritor acabou de ser criado para este processo.
        Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
    };
    // SAFETY: chamadas ao sistema sem ponteiros.
    let owner = owned(unsafe { libc::syscall(libc::SYS_pidfd_open, small("pid")?, 0) }, "pidfd_open")?;
    let fd = owned(unsafe { libc::syscall(libc::SYS_pidfd_getfd, owner.as_raw_fd(), small("fd")?, 0) }, "pidfd_getfd")?;
    drawn(&fd)?;

    let (device, queue) = gpui_renderer_wgpu::WgpuContext::shared_device().ok_or("a GPUI não expôs o device wgpu")?;
    let (width, height) = (small("width")? as u32, small("height")? as u32);
    let most = device.limits().max_texture_dimension_2d;
    if width == 0 || height == 0 || width > most || height > most { return Err(format!("textura de {width}x{height}")); }
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let describe = |label, format, usage| wgpu::TextureDescriptor {
        label: Some(label), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format, usage, view_formats: &[],
        texture_binding_view_dimension: None,
    };
    // SAFETY: o descritor e as medidas são os da textura que a página entregou, e ela só a solta depois da nossa confirmação.
    let source = unsafe {
        let hal = device.as_hal::<wgpu::hal::api::Vulkan>().ok_or("o app não está em Vulkan")?;
        let imported = hal.texture_from_dmabuf_fd(fd, &wgpu::hal::TextureDescriptor {
            label: Some("assistente"), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
            usage: wgpu::wgt::TextureUses::RESOURCE, memory_flags: wgpu::hal::MemoryFlags::empty(), texture_binding_view_dimension: None, view_formats: vec![],
        }, modifier, number("stride")?, number("offset")?).map_err(|e| format!("importar textura: {e}"))?;
        drop(hal);
        device.create_texture_from_hal::<wgpu::hal::api::Vulkan>(imported, &describe("assistente", format, wgpu::TextureUsages::TEXTURE_BINDING), wgpu::wgt::TextureUses::RESOURCE, true)
    };
    let target = wgpu::TextureFormat::Rgba8Unorm;
    let texture = reuse.filter(|(old, texture)| *old == device && texture.size() == size && texture.usage().contains(wgpu::TextureUsages::RENDER_ATTACHMENT))
        .map_or_else(|| device.create_texture(&describe("navegador", target, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT)), |(_, texture)| texture);
    let pipeline = {
        let mut kept = PIPELINE.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.as_ref().is_none_or(|(old, _)| *old != device) {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("assistente"), source: wgpu::ShaderSource::Wgsl(UNPREMULTIPLY.into()) });
            let made = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("assistente"), layout: None,
                vertex: wgpu::VertexState { module: &module, entry_point: Some("whole"), compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("plain"), compilation_options: Default::default(), targets: &[Some(target.into())] }),
                multiview_mask: None, cache: None,
            });
            *kept = Some((device.clone(), made));
        }
        kept.as_ref().map(|(_, pipeline)| pipeline.clone()).ok_or("sem pipeline")?
    };
    let bound = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("assistente"), layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&source.create_view(&Default::default())) }] });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let view = texture.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("assistente"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, depth_slice: None, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bound, &[]);
        pass.draw(0..3, 0..1);
    }
    queue.submit([encoder.finish()]);
    let (done, finished) = mpsc::channel();
    queue.on_submitted_work_done(move || { let _ = done.send(()); });
    // Em voltas curtas: a espera do próprio `poll` segura a tranca de que a interface precisa para apresentar o quadro dela.
    let until = Instant::now() + COPY_WAIT;
    loop {
        device.poll(wgpu::PollType::Poll).map_err(|e| e.to_string())?;
        if finished.recv_timeout(Duration::from_micros(500)).is_ok() { return Ok((device, texture)); }
        if Instant::now() > until { return Err("a placa não terminou de copiar a textura".into()); }
    }
}
