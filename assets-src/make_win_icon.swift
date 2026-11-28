import AppKit
// Rounded-rectangle app icon for Windows from the CatHide artwork: transparent corners,
// small margin, soft shadow, faint outline so the white tile reads on light backgrounds.
let args = CommandLine.arguments
let src = NSImage(contentsOfFile: args[1])!.cgImage(forProposedRect: nil, context: nil, hints: nil)!
let size = 1024
let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8,
                           samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                           bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
let s = CGFloat(size)
let margin = s * 0.035
let body = CGRect(x: margin, y: margin + s * 0.006, width: s - margin * 2, height: s - margin * 2)
let radius = body.width * 0.225
let path = NSBezierPath(roundedRect: body, xRadius: radius, yRadius: radius)
let shadow = NSShadow()
shadow.shadowColor = NSColor.black.withAlphaComponent(0.22)
shadow.shadowBlurRadius = s * 0.016
shadow.shadowOffset = NSSize(width: 0, height: -s * 0.006)
NSGraphicsContext.saveGraphicsState(); shadow.set(); NSColor.white.setFill(); path.fill(); NSGraphicsContext.restoreGraphicsState()
NSGraphicsContext.saveGraphicsState()
path.addClip()
let ctx = NSGraphicsContext.current!.cgContext
ctx.interpolationQuality = .high
ctx.draw(src, in: body)
NSGraphicsContext.restoreGraphicsState()
let inner = NSBezierPath(roundedRect: body.insetBy(dx: s * 0.003, dy: s * 0.003), xRadius: radius, yRadius: radius)
inner.lineWidth = s * 0.006
NSColor.black.withAlphaComponent(0.10).setStroke()
inner.stroke()
NSGraphicsContext.restoreGraphicsState()
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: args[2]))
