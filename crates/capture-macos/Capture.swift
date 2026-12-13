// Minimal bridge for Apple's capture and encoding frameworks. All callback
// state and writer access is serialized on a single high-priority queue.
import Foundation
import AVFoundation
import ScreenCaptureKit
import VideoToolbox
import AppKit
typealias Obj = [String:Any]
typealias Poll = @convention(c) (UnsafeRawPointer, Int32) -> Int32
func fail(_ s:String)->NSError { NSError(domain:"QuarkRec",code:1,userInfo:[NSLocalizedDescriptionKey:s]) }
func json(_ obj:Any)throws->String{String(decoding:try JSONSerialization.data(withJSONObject:obj),as:UTF8.self)}

final class Engine:NSObject,SCStreamOutput,SCStreamDelegate,AVCaptureAudioDataOutputSampleBufferDelegate {
    let q=DispatchQueue(label:"dev.jeanribeiro.quarkrec.media",qos:.userInitiated)
    var writer:AVAssetWriter?
    var video:AVAssetWriterInput?
    var sound:AVAssetWriterInput?
    var first:CMTime?
    var offset=CMTime.zero
    var pauseStart:CMTime?
    var frameDuration=CMTime(value:1,timescale:30)
    // ScreenCaptureKit timestamps and the host clock are monotonic. A static
    // window can stop delivering video frames while sound continues.
    func hostTime() -> CMTime { CMClockGetTime(CMClockGetHostTimeClock()) }
    func updateClock(_ state:Int32) {
        guard let origin=first else{return}
        let now=hostTime()
        if state==1 {
            if !paused {pauseStart=now;paused=true}
            return
        }
        if let start=pauseStart {
            offset=offset+(now-start)
            pauseStart=nil;paused=false
            mic.removeAll(keepingCapacity:true);system.removeAll(keepingCapacity:true)
        }
        let elapsed=now-origin-offset
        // Hold a little input for callback jitter and consume the rest at stop.
        let until=state==2 ? elapsed : elapsed-CMTime(value:60,timescale:1000)
        if until.isNumeric && until.seconds>=0 {mix(until:until)}
    }
    var paused=false
    var issue:Error?
    var samples:Int64=0
    var mic:[Float]=[],system:[Float]=[]
    var micGain:Float=1,sysGain:Float=1
    var level:Int32=0
    var entered=false
    let audioFormat=AVAudioFormat(commonFormat:.pcmFormatFloat32,sampleRate:48000,channels:2,interleaved:true)!
    let micSession=AVCaptureSession()
    func attachMic(_ name:String) async throws {
        guard await AVCaptureDevice.requestAccess(for:.audio) else {throw fail("Microphone permission denied")}
        guard let d=name.isEmpty ? AVCaptureDevice.default(for:.audio) : AVCaptureDevice.devices(for:.audio).first(where:{$0.localizedName==name}) else {throw fail("Microphone unavailable")}
        let input=try AVCaptureDeviceInput(device:d)
        let output=AVCaptureAudioDataOutput()
        output.setSampleBufferDelegate(self,queue:q)
        guard micSession.canAddInput(input) else {throw fail("Cannot open microphone")}
        micSession.addInput(input)
        guard micSession.canAddOutput(output) else {throw fail("Cannot open audio output")}
        micSession.addOutput(output)
        micSession.startRunning()
    }
    func receiveAudio(_ b:CMSampleBuffer,_ isMic:Bool){
        guard !paused,let fmt=b.formatDescription,let source=AVAudioFormat(cmAudioFormatDescription:fmt) as AVAudioFormat?,
            let input=AVAudioPCMBuffer(pcmFormat:source,frameCapacity:AVAudioFrameCount(b.numSamples)),let converter=AVAudioConverter(from:source,to:audioFormat) else{return}
        input.frameLength=input.frameCapacity
        guard CMSampleBufferCopyPCMDataIntoAudioBufferList(b,at:0,frameCount:Int32(b.numSamples),into:input.mutableAudioBufferList)==noErr,
             let result=AVAudioPCMBuffer(pcmFormat:audioFormat,frameCapacity:AVAudioFrameCount(Double(b.numSamples)*48000/source.sampleRate)+128) else{return}
        var supplied=false
        _=converter.convert(to:result,error:nil){_,out in if supplied{out.pointee = .noDataNow;return nil};supplied=true;out.pointee = .haveData;return input}
        guard let data=result.floatChannelData else{return}
        let values=UnsafeBufferPointer(start:data[0],count:Int(result.frameLength)*2)
        level=Int32(min(100,values.reduce(Float(0)){max($0,abs($1))}*100))
        if isMic {mic.append(contentsOf:values); if mic.count>24000{mic.removeFirst(mic.count-24000)}}
        else {system.append(contentsOf:values); if system.count>24000{system.removeFirst(system.count-24000)}}
    }
    func mix(until:CMTime){
        guard let a=sound else{return}
        let end=CMTimeConvertScale(until,timescale:48000,method:.roundTowardZero).value
        while end>samples && a.isReadyForMoreMediaData {
            let count=min(Int(end-samples),1024)
            guard let out=AVAudioPCMBuffer(pcmFormat:audioFormat,frameCapacity:AVAudioFrameCount(count)),let p=out.floatChannelData else{return}
            out.frameLength=AVAudioFrameCount(count)
            for k in 0..<(2*count){let x = k<mic.count ? mic[k]*micGain : 0
                let y = k<system.count ? system[k]*sysGain : 0
                p[0][k]=max(-1,min(1,x+y))}
            mic.removeFirst(min(count*2,mic.count));system.removeFirst(min(count*2,system.count))
            var buf:CMSampleBuffer?
            var timing=CMSampleTimingInfo(duration:CMTime(value:1,timescale:48000),presentationTimeStamp:CMTime(value:samples,timescale:48000),decodeTimeStamp:.invalid)
            guard CMSampleBufferCreate(allocator:kCFAllocatorDefault,dataBuffer:nil,dataReady:false,makeDataReadyCallback:nil,refcon:nil,formatDescription:audioFormat.formatDescription,sampleCount:count,sampleTimingEntryCount:1,sampleTimingArray:&timing,sampleSizeEntryCount:0,sampleSizeArray:nil,sampleBufferOut:&buf)==noErr,let b=buf,
                  CMSampleBufferSetDataBufferFromAudioBufferList(b,blockBufferAllocator:kCFAllocatorDefault,blockBufferMemoryAllocator:kCFAllocatorDefault,flags:0,bufferList:out.audioBufferList)==noErr else{issue=fail("Audio conversion failed");return}
            CMSampleBufferSetDataReady(b)
            if !a.append(b){issue=writer?.error ?? fail("Audio write failed");return}
            samples+=Int64(count)
        }
    }
    func captureOutput(_ output:AVCaptureOutput,didOutput sampleBuffer:CMSampleBuffer,from connection:AVCaptureConnection){receiveAudio(sampleBuffer,true)}
    func stream(_ stream:SCStream,didStopWithError error:Error){q.async{self.issue=error}}
    func stream(_ stream:SCStream,didOutputSampleBuffer b:CMSampleBuffer,of type:SCStreamOutputType){
        guard b.isValid,!paused else{return}
        if type == .audio {receiveAudio(b,false);return}
        guard type == .screen,let v=video,v.isReadyForMoreMediaData,b.imageBuffer != nil else{return}
        let pts=b.presentationTimeStamp
        if first==nil {
            first=pts
            mic.removeAll(keepingCapacity:true);system.removeAll(keepingCapacity:true)
        }
        let t=pts-first!-offset
        guard t.isNumeric,t.seconds>=0 else{return}
        var timing=CMSampleTimingInfo(duration:frameDuration,presentationTimeStamp:t,decodeTimeStamp:.invalid)
        var copy:CMSampleBuffer?
        guard CMSampleBufferCreateCopyWithNewTiming(allocator:kCFAllocatorDefault,sampleBuffer:b,sampleTimingEntryCount:1,sampleTimingArray:&timing,sampleBufferOut:&copy)==noErr,let sample=copy,v.append(sample) else{issue=fail("Video write failed. "+(writer?.error?.localizedDescription ?? ""));return}
        entered=true
    }
}
func execute(_ v:Obj,_ ctx:UnsafeRawPointer,_ cb:@escaping Poll) async throws -> String{
 let op=v["op"] as! String
 if op=="mics" {return try json(AVCaptureDevice.devices(for:.audio).map{$0.localizedName})}
 let e=Engine()
 let settings=v["settings"] as? Obj ?? [:]
 let useMic=settings["microphone"] as? Bool ?? false
 if useMic{try await e.attachMic(settings["microphoneDevice"] as? String ?? "")}
 defer{if useMic{e.micSession.stopRunning()}}
 if op=="meter" && useMic {
    while cb(ctx,100+e.q.sync{e.level}) != 2 {try await Task.sleep(nanoseconds:80000000)}
    return ""
 }
 let content:SCShareableContent
 do {content=try await SCShareableContent.excludingDesktopWindows(true,onScreenWindowsOnly:true)}
 catch {throw fail("Check System Settings → Privacy & Security → Screen Recording. "+error.localizedDescription)}
 if op=="meter" {
    guard let d=content.displays.first else{throw fail("No display available for desktop audio")}
    let filter=SCContentFilter(display:d,excludingWindows:[])
    let cfg=SCStreamConfiguration()
    cfg.width=16;cfg.height=16
    cfg.capturesAudio=true;cfg.excludesCurrentProcessAudio=true
    cfg.sampleRate=48000;cfg.channelCount=2
    let stream=SCStream(filter:filter,configuration:cfg,delegate:e)
    try stream.addStreamOutput(e,type:.audio,sampleHandlerQueue:e.q)
    try await stream.startCapture()
    while cb(ctx,100+e.q.sync{e.level}) != 2 && e.q.sync(execute:{e.issue==nil}) {
        try await Task.sleep(nanoseconds:80000000)
    }
    try? await stream.stopCapture()
    if let issue=e.q.sync(execute:{e.issue}) {throw issue}
    return ""
 }
 if op=="list" {
    if v["window"] as! Bool {return try json(content.windows.filter{$0.owningApplication?.processID != getpid() && $0.windowLayer==0 && $0.frame.width>15 && $0.frame.height>15}.map{w->Obj in ["name":w.title ?? w.owningApplication?.applicationName ?? "Window","id":w.windowID,"window":true,"width":Int(w.frame.width),"height":Int(w.frame.height)]})}
    return try json(content.displays.enumerated().map{i,d->Obj in ["name":"Display \(i+1) · \(d.width) × \(d.height)","id":d.displayID,"width":d.width,"height":d.height,"window":false]})
 }
 let src=v["source"] as! Obj, id=(src["id"] as! NSNumber).uint32Value
 let filter:SCContentFilter
 if src["window"] as! Bool {
    guard let w=content.windows.first(where:{$0.windowID==id})else{throw fail("Window closed")}
    filter=SCContentFilter(desktopIndependentWindow:w)
 }else{
    guard let d=content.displays.first(where:{$0.displayID==id})else{throw fail("Monitor disconnected")}
    filter=SCContentFilter(display:d,excludingApplications:content.applications.filter{$0.processID==getpid()},exceptingWindows:[])
 }
 let cfg=SCStreamConfiguration(), fps=settings["frameRate"] as! Int
 cfg.width=v["width"] as! Int;cfg.height=v["height"] as! Int
 let crop=v["crop"] as! [String:Int]
 if !(src["window"] as! Bool) {cfg.sourceRect=CGRect(x:crop["x"]!,y:crop["y"]!,width:crop["width"]!,height:crop["height"]!)}
 cfg.minimumFrameInterval=CMTime(value:1,timescale:Int32(fps));cfg.queueDepth=4;cfg.showsCursor=settings["cursor"] as! Bool
 e.frameDuration=cfg.minimumFrameInterval
 cfg.pixelFormat=kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
 cfg.capturesAudio=settings["systemAudio"] as! Bool;cfg.excludesCurrentProcessAudio=true;cfg.sampleRate=48000;cfg.channelCount=2
 let writer=try AVAssetWriter(outputURL:URL(fileURLWithPath:v["path"] as! String),fileType:.mp4)
 writer.movieFragmentInterval=CMTime(value:1,timescale:1)
 let mode=settings["encoder"] as! Int
 let spec:[String:Any]=[kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder as String:mode != 2,kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder as String:mode==1]
 let video=AVAssetWriterInput(mediaType:.video,outputSettings:[AVVideoCodecKey:AVVideoCodecType.h264,AVVideoWidthKey:cfg.width,AVVideoHeightKey:cfg.height,AVVideoEncoderSpecificationKey:spec,AVVideoCompressionPropertiesKey:[AVVideoAverageBitRateKey:v["bits"]!,AVVideoMaxKeyFrameIntervalKey:fps,AVVideoAllowFrameReorderingKey:false]])
 video.expectsMediaDataInRealTime=true
 guard writer.canAdd(video) else{throw fail("Encoder unavailable")}
 writer.add(video);e.writer=writer;e.video=video
 let stream=SCStream(filter:filter,configuration:cfg,delegate:e)
 try stream.addStreamOutput(e,type:.screen,sampleHandlerQueue:e.q)
 if cfg.capturesAudio || useMic {
   let a=AVAssetWriterInput(mediaType:.audio,outputSettings:[AVFormatIDKey:kAudioFormatMPEG4AAC,AVSampleRateKey:48000,AVNumberOfChannelsKey:2,AVEncoderBitRateKey:160000])
   a.expectsMediaDataInRealTime=true;guard writer.canAdd(a) else{throw fail("AAC unavailable")};writer.add(a);e.sound=a
   e.micGain=Float(settings["micVolume"] as! Int)/100;e.sysGain=Float(settings["desktopVolume"] as! Int)/100
   if cfg.capturesAudio{try stream.addStreamOutput(e,type:.audio,sampleHandlerQueue:e.q)}
 }
 guard writer.startWriting() else{throw writer.error ?? fail("Cannot create MP4")};writer.startSession(atSourceTime:.zero)
 try await stream.startCapture()
 let start=Date()
 while true{
   let state=e.q.sync{()->Int32 in
     _=cb(ctx,100+e.level)
     let now=cb(ctx,e.entered ? 1:0)
     e.updateClock(now)
     if !e.entered && Date().timeIntervalSince(start)>12{e.issue=fail("No video frames")}
     return e.issue==nil ? now : 2
   }
   if state==2{break}
   try await Task.sleep(nanoseconds:20000000)
 }
 try? await stream.stopCapture()
 e.q.sync{
    if let first=e.first, e.entered {
       let end=(e.pauseStart ?? e.hostTime())-first-e.offset
       if end.isNumeric && end.seconds>0 {writer.endSession(atSourceTime:end)}
    }
    video.markAsFinished();e.sound?.markAsFinished();e.video=nil;e.sound=nil
 }
 await writer.finishWriting()
 if let err=e.q.sync(execute:{e.issue}) ?? writer.error {throw err}
 return ""
}
@_cdecl("qr_call") public func bridge(_ input:UnsafePointer<CChar>,_ ctx:UnsafeRawPointer,_ cb:@escaping @convention(c)(UnsafeRawPointer,Int32)->Int32)->UnsafeMutablePointer<CChar>?{
 let v=try! JSONSerialization.jsonObject(with:Data(String(cString:input).utf8)) as! Obj
 let sem=DispatchSemaphore(value:0);var result=""
 Task{do{result=try await execute(v,ctx,cb)}catch{result="!"+error.localizedDescription};sem.signal()}
 sem.wait();return strdup(result)
}
@_cdecl("qr_free") public func releaseString(_ p:UnsafeMutablePointer<CChar>){free(p)}
