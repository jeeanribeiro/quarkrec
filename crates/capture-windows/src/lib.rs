#![cfg(windows)]
mod sink;

use anyhow::{Result,Context as _,anyhow,ensure};
use qr_core::{Control,Crop,Job,Source};
use std::{sync::{Arc,Mutex,mpsc::{sync_channel,SyncSender}},time::{Instant,Duration}};
use cpal::traits::{DeviceTrait,HostTrait,StreamTrait};
use windows::{core::Interface,Win32::Graphics::Direct3D11::*};
use windows_capture::{capture::{GraphicsCaptureApiHandler,Context},frame::Frame,graphics_capture_api::InternalCaptureControl,monitor::Monitor,window::Window,settings::*};

pub fn sources(window:bool)->Result<Vec<Source>>{
 if window{Ok(Window::enumerate()?.into_iter().filter(|w|w.process_id().ok()!=Some(std::process::id())).filter_map(|w|{
 let name=w.title().ok()?;if name.trim().is_empty(){return None}
 Some(Source{name,id:w.as_raw_hwnd() as u64,width:w.width().ok()?.max(1) as _,height:w.height().ok()?.max(1) as _,window:true})
 }).collect())}else{
 let primary=Monitor::primary()?.as_raw_hmonitor();
 let mut ms=Monitor::enumerate()?;ms.sort_by_key(|m|m.as_raw_hmonitor()!=primary);
 ms.into_iter().enumerate().map(|(i,m)|{
 let (width,height)=(m.width()?,m.height()?);Ok(Source{id:m.as_raw_hmonitor() as _,width,height,name:format!("Display {}  ·  {width} × {height}",i+1),window:false})
 }).collect()}
}
pub fn microphones()->Vec<String>{
 cpal::default_host().input_devices().into_iter().flatten().map(|d|d.to_string()).collect()
}
struct Sound{ring:Arc<Mutex<qr_audio::Ring>>,gain:u32,_stream:cpal::Stream}
fn audio(mic:bool,gain:u32,name:&str,c:&Control)->Result<Sound>{
 let h=cpal::default_host();
 let d=if !mic{h.default_output_device()}else if name.is_empty(){h.default_input_device()}else{h.input_devices()?.find(|d|d.to_string()==name)}.context("Audio device unavailable")?;
 let cfg=if mic{d.default_input_config()?}else{d.default_output_config()?};
 let ring=Arc::new(Mutex::new(qr_audio::Ring::default()));let dest=ring.clone();
 let ctl=c.clone();let notify=c.clone();
 let fmt=cfg.sample_format();let cfg=cfg.config();let channels=cfg.channels as usize;let rate=cfg.sample_rate;
 let push=move|samples:&[f32]|{
 if ctl.paused(){return}
 let peak=samples.iter().fold(0f32,|a,v|a.max(v.abs()));ctl.set_level((peak*100.) as u8);
 if let Ok(mut b)=dest.try_lock(){b.push(samples,channels,rate)}
 };
 let err=move|e|notify.warn(format!("Audio disconnected • {e}"));
 let stream=match fmt{
 cpal::SampleFormat::F32=>d.build_input_stream(cfg,move|data:&[f32],_|push(data),err,None)?,
 cpal::SampleFormat::I16=>d.build_input_stream(cfg,move|data:&[i16],_|push(&data.iter().map(|x|*x as f32/32768.).collect::<Vec<_>>()),err,None)?,
 _=>anyhow::bail!("Unsupported audio input format: {fmt:?}")};
 stream.play()?;Ok(Sound{ring,gain,_stream:stream})
}
pub fn meter(s:qr_core::Settings,c:Control)->Result<()>{
 let _input=audio(s.microphone,100,&s.microphone_device,&c)?;
 while !c.stopped(){std::thread::sleep(Duration::from_millis(50))} Ok(())
}
enum Picture {Gpu(ID3D11Device,ID3D11Texture2D),Cpu(Vec<u8>)}
struct Grab{flags:Flags,seen:Option<(u32,u32)>,last:Option<Instant>}
struct Flags{tx:SyncSender<(Picture,u32,u32)>,c:Control,crop:Crop,gpu:bool,interval:Duration}
impl GraphicsCaptureApiHandler for Grab{
 type Error=anyhow::Error;type Flags=Flags;
 fn new(ctx:Context<Flags>)->Result<Self>{
 if ctx.flags.gpu{
 // SAFETY: enable D3D11 synchronization before sharing the device with MF.
 unsafe{let mt:ID3D11Multithread=ctx.device_context.cast()?;let _=mt.SetMultithreadProtected(true);}
 }
 Ok(Self{flags:ctx.flags,seen:None,last:None})}
 fn on_frame_arrived(&mut self,f:&mut Frame,stop:InternalCaptureControl)->Result<()>{
 let a=&self.flags;
 if a.c.stopped(){stop.stop();return Ok(())}
 if a.c.paused()||self.last.is_some_and(|t|t.elapsed()<a.interval){return Ok(())}
 let (w,h)=(f.width().min(f.desc().Width),f.height().min(f.desc().Height));
 if w<16||h<16{return Ok(())}
 let crop=a.crop.checked(w,h)?;
 if self.seen.is_some_and(|size|size!=(crop.width,crop.height)){
 a.c.warn("Source dimensions changed. Saved this take.");a.c.stop();stop.stop();return Ok(())}
 self.seen=Some((crop.width,crop.height));
 let x=crop.x;let y=crop.y;let right=x+crop.width;let bottom=y+crop.height;
 let pic=if a.gpu{
 // SAFETY: the checked box is inside this frame, and the destination is the
 // exact size of the box. We never queue a borrowed WGC frame-pool surface.
 unsafe{
 let desc=D3D11_TEXTURE2D_DESC{Width:crop.width,Height:crop.height,BindFlags:D3D11_BIND_SHADER_RESOURCE.0 as u32,MiscFlags:0,CPUAccessFlags:0,Usage:D3D11_USAGE_DEFAULT,..*f.desc()};
 let mut tex=None;f.device().CreateTexture2D(&desc,None,Some(&mut tex))?;let tex=tex.unwrap();
 let rect=D3D11_BOX{left:x,top:y,front:0,right,bottom,back:1};
 f.device_context().CopySubresourceRegion(&tex,0,0,0,0,f.as_raw_texture(),0,Some(&rect));
 Picture::Gpu(f.device().clone(),tex)}
 }else{
 let mut b=f.buffer_crop(x,y,right,bottom)?;let stride=b.row_pitch() as usize;
 let mut bytes=Vec::with_capacity((crop.width*crop.height*4)as usize);
 for row in b.as_raw_buffer().chunks_exact(stride).take(crop.height as usize){bytes.extend_from_slice(&row[..crop.width as usize*4]);}
 Picture::Cpu(bytes)
 };
 self.last=Some(Instant::now());let _=a.tx.try_send((pic,crop.width,crop.height));Ok(())
 }
 fn on_closed(&mut self)->Result<()>{self.flags.c.warn("Capture source closed");self.flags.c.stop();Ok(())}
}
pub fn run(j:&Job,c:&Control)->Result<()>{
 let _rt=sink::Runtime::init()?;
 let mut last=anyhow!("No encoder");
 for &gpu in qr_encoder::attempts(j.settings.encoder){
 match record(j,c,gpu){
 Ok(())=>return Ok(()),Err(e) if c.running()||c.stopped()=>return Err(e),Err(e)=>{last=e;if gpu&&j.settings.encoder==0{c.warn(format!("Using CPU fallback • {last:#}"))}}
 }
 }
 Err(last)
}
fn record(j:&Job,c:&Control,gpu:bool)->Result<()>{
 let s=&j.settings;let fps=s.frame_rate as u64;
 let (tx,rx)=sync_channel(2);
 let flags=Flags{tx,c:c.clone(),crop:j.crop,gpu,interval:Duration::from_micros(800000/fps)};
 let cursor=if s.cursor{CursorCaptureSettings::Default}else{CursorCaptureSettings::WithoutCursor};
 macro_rules! start{($item:expr)=>{Grab::start_free_threaded(Settings::new($item,cursor,DrawBorderSettings::Default,SecondaryWindowSettings::Default,MinimumUpdateIntervalSettings::Default,DirtyRegionSettings::Default,ColorFormat::Bgra8,flags)).map_err(|e|anyhow!("{e:?}"))?}}
 let capture=if j.source.window{start!(Window::from_raw_hwnd(j.source.id as _))}else{start!(Monitor::from_raw_hmonitor(j.source.id as _))};
 let result=(||->Result<()>{
 let (mut image,w,h)=rx.recv_timeout(Duration::from_secs(6)).context("No frames. Restore the source window and try again")?;
 let device=match &image{Picture::Gpu(d,_)=>Some(d),_=>None};
 let mut writer=sink::Sink::create(&j.path,s,w,h,device,gpu)?;
 let mut inputs=Vec::new();
 if s.microphone{inputs.push(audio(true,s.mic_volume,&s.microphone_device,c).context("Microphone unavailable")?)}
 if s.system_audio{inputs.push(audio(false,s.desktop_volume,"",c).context("System audio unavailable")?)}
 let (mut tick,mut samples)=(0u64,0u64);
 let mut mixed=vec![0f32;2*48000/fps as usize];
 while !c.stopped()&&!capture.is_finished(){
 if c.paused(){for a in &inputs{a.ring.lock().unwrap().clear()}std::thread::sleep(Duration::from_millis(25));continue}
 let next=Duration::from_nanos(tick*1_000_000_000/fps);
 let elapsed=c.elapsed();
 if next>elapsed{std::thread::sleep((next-elapsed).min(Duration::from_millis(8)));continue}
 while let Ok((new,_,_))=rx.try_recv(){image=new}
 let stamp=(tick*10_000_000/fps)as i64;
 let dt=(((tick+1)*10_000_000/fps)as i64)-stamp;
 match &image{Picture::Cpu(b)=>writer.pixels(b,stamp,dt)?,Picture::Gpu(_,t)=>writer.texture(t,stamp,dt)?}
 c.start();
 if !inputs.is_empty(){
 mixed.fill(0.);for a in &inputs{a.ring.lock().unwrap().mix(&mut mixed,a.gain)}
 writer.pcm(&qr_audio::pcm(&mixed),samples)?;samples+=48000/fps;
 }
 tick+=1;
 ensure!(elapsed.as_secs()<tick/fps+5,"Encoder cannot sustain this resolution. Try a lower frame rate.");
 }
 writer.finish()
 })();
 let stopped=capture.stop();result?;stopped.map_err(|e|anyhow!("{e:?}"))?;Ok(())
}

