// Zeichnet die Bildschirmaufnahme der Beispiel-Besprechung: 1160 Sekunden, ein Bild je Sekunde, ein paar Hundert KB.
// Aufruf: swift film.swift bild1.png bild2.png bild3.png ziel.mp4
import AVFoundation
import CoreText
import ImageIO

let args = CommandLine.arguments, size = (w: 640, h: 416), length = 1160
let pictures = args[1...3].map { p -> CGImage in CGImageSourceCreateImageAtIndex(CGImageSourceCreateWithURL(URL(fileURLWithPath: p) as CFURL, nil)!, 0, nil)! }
let out = URL(fileURLWithPath: args[4])
try? FileManager.default.removeItem(at: out)
let writer = try AVAssetWriter(outputURL: out, fileType: .mp4)
writer.shouldOptimizeForNetworkUse = true
let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
    AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: size.w, AVVideoHeightKey: size.h,
    AVVideoCompressionPropertiesKey: [AVVideoAverageBitRateKey: 1500, AVVideoMaxKeyFrameIntervalKey: 60, AVVideoProfileLevelKey: AVVideoProfileLevelH264MainAutoLevel],
])
let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA, kCVPixelBufferWidthKey as String: size.w, kCVPixelBufferHeightKey as String: size.h])
writer.add(input)
writer.startWriting()
writer.startSession(atSourceTime: .zero)
let font = CTFontCreateWithName("Menlo-Bold" as CFString, 15, nil)
for t in 0..<length {
    while !input.isReadyForMoreMediaData { usleep(1000) }
    var buffer: CVPixelBuffer?
    CVPixelBufferPoolCreatePixelBuffer(nil, adaptor.pixelBufferPool!, &buffer)
    let b = buffer!
    CVPixelBufferLockBaseAddress(b, [])
    let g = CGContext(data: CVPixelBufferGetBaseAddress(b), width: size.w, height: size.h, bitsPerComponent: 8, bytesPerRow: CVPixelBufferGetBytesPerRow(b), space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    g.draw(pictures[(t / 90) % 3], in: CGRect(x: 0, y: 0, width: size.w, height: size.h))
    // Die laufende Uhr zeigt beim Springen, wo man ist
    g.setFillColor(CGColor(red: 0.1, green: 0.14, blue: 0.12, alpha: 1))
    g.fill(CGRect(x: size.w - 74, y: 8, width: 66, height: 24))
    let text = NSAttributedString(string: String(format: "%02d:%02d", t / 60, t % 60), attributes: [.init(kCTFontAttributeName as String): font, .init(kCTForegroundColorAttributeName as String): CGColor(red: 0.55, green: 0.8, blue: 0.6, alpha: 1)])
    g.textPosition = CGPoint(x: size.w - 64, y: 15)
    CTLineDraw(CTLineCreateWithAttributedString(text), g)
    CVPixelBufferUnlockBaseAddress(b, [])
    adaptor.append(b, withPresentationTime: CMTime(value: CMTimeValue(t), timescale: 1))
}
input.markAsFinished()
writer.endSession(atSourceTime: CMTime(value: CMTimeValue(length), timescale: 1))
let done = DispatchSemaphore(value: 0)
writer.finishWriting { done.signal() }
done.wait()
if writer.status != .completed { fatalError("\(String(describing: writer.error))") }
