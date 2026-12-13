//! D3D11 VideoProcessor scales and converts compositor BGRA to NV12 without
//! reading pixels back to the CPU. Each output is retained by Media Foundation.
use anyhow::{Context, Result};
use std::mem::ManuallyDrop;
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::*},
    core::Interface,
};
pub struct Converter {
    device: ID3D11Device,
    video: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    desc: D3D11_TEXTURE2D_DESC,
}
impl Converter {
    pub fn new(
        device: &ID3D11Device,
        iw: u32,
        ih: u32,
        ow: u32,
        oh: u32,
        fps: u32,
    ) -> Result<Self> {
        let rate = DXGI_RATIONAL {
            Numerator: fps,
            Denominator: 1,
        };
        // SAFETY: only interfaces on this WGC device are used. The device has
        // multithread protection enabled before the capture pool starts.
        unsafe {
            let video: ID3D11VideoDevice = device.cast()?;
            let context: ID3D11VideoContext = device.GetImmediateContext()?.cast()?;
            let enumerator =
                video.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                    InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                    InputFrameRate: rate,
                    InputWidth: iw,
                    InputHeight: ih,
                    OutputFrameRate: rate,
                    OutputWidth: ow,
                    OutputHeight: oh,
                    Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
                })?;
            let processor = video.CreateVideoProcessor(&enumerator, 0)?;
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            let desc = D3D11_TEXTURE2D_DESC {
                Width: ow,
                Height: oh,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            Ok(Self {
                device: device.clone(),
                video,
                context,
                enumerator,
                processor,
                desc,
            })
        }
    }
    pub fn convert(&self, input: &ID3D11Texture2D) -> Result<ID3D11Texture2D> {
        // SAFETY: we supply one valid texture, no past/future surfaces, and release
        // the COM input view exactly once even if the processor rejects the blit.
        unsafe {
            let mut src = None;
            self.video
                .CreateVideoProcessorInputView(
                    input,
                    &self.enumerator,
                    &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                        ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                        ..Default::default()
                    },
                    Some(&mut src),
                )
                .context("input view")?;
            let mut surface = None;
            self.device
                .CreateTexture2D(&self.desc, None, Some(&mut surface))
                .context("NV12 surface")?;
            let surface = surface.unwrap();
            let mut dst = None;
            self.video
                .CreateVideoProcessorOutputView(
                    &surface,
                    &self.enumerator,
                    &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                        ..Default::default()
                    },
                    Some(&mut dst),
                )
                .context("output view")?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(src),
                ..Default::default()
            };
            let result = self.context.VideoProcessorBlt(
                &self.processor,
                &dst.unwrap(),
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result.context("video blit")?;
            Ok(surface)
        }
    }
}
