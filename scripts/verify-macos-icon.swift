// Validate the packaged app through the same workspace API used for file icons.
// Usage: swift scripts/verify-macos-icon.swift APP EXPECTED_ICNS [EVIDENCE_DIR]
import AppKit
import UniformTypeIdentifiers

struct InvalidIcon: LocalizedError {
    let errorDescription: String?
    init(_ message: String) { errorDescription = message }
}

func require(_ condition: Bool, _ message: String) throws {
    if !condition { throw InvalidIcon(message) }
}

func render(_ image: NSImage) throws -> NSBitmapImageRep {
    guard let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: 128, pixelsHigh: 128,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
        isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 512, bitsPerPixel: 32
    ), let context = NSGraphicsContext(bitmapImageRep: bitmap) else {
        throw InvalidIcon("Cannot create icon bitmap")
    }
    NSGraphicsContext.saveGraphicsState()
    defer { NSGraphicsContext.restoreGraphicsState() }
    NSGraphicsContext.current = context
    NSColor.clear.setFill()
    NSRect(x: 0, y: 0, width: 128, height: 128).fill(using: .copy)
    image.draw(in: NSRect(x: 0, y: 0, width: 128, height: 128))
    return bitmap
}

do {
    try require((3...4).contains(CommandLine.arguments.count),
                "Usage: verify-macos-icon.swift APP EXPECTED_ICNS [EVIDENCE_DIR]")
    let app = URL(fileURLWithPath: CommandLine.arguments[1]).standardizedFileURL
    let expected = URL(fileURLWithPath: CommandLine.arguments[2])
    let plistData = try Data(contentsOf: app.appendingPathComponent("Contents/Info.plist"))
    let plist = try PropertyListSerialization.propertyList(from: plistData, format: nil) as? [String: Any]
    guard let name = plist?["CFBundleIconFile"] as? String, !name.isEmpty else {
        throw InvalidIcon("CFBundleIconFile is missing in \(app.path)")
    }
    try require(name == (name as NSString).lastPathComponent, "Icon must be a resource filename")
    let filename = (name as NSString).pathExtension.isEmpty ? name + ".icns" : name
    let resource = app.appendingPathComponent("Contents/Resources/" + filename)
    try require(FileManager.default.fileExists(atPath: resource.path),
                "Declared icon does not exist: \(resource.path)")
    let iconData = try Data(contentsOf: resource)
    let expectedData = try Data(contentsOf: expected)
    try require(iconData == expectedData, "Bundled icon differs from the source artwork")
    guard let icon = NSImage(data: iconData), icon.isValid else {
        throw InvalidIcon("macOS cannot decode the bundled icon")
    }
    _ = try render(icon)
    let resolved = try render(NSWorkspace.shared.icon(forFile: app.path))
    let generic = try render(NSWorkspace.shared.icon(for: .applicationBundle))
    guard let resolvedPixels = resolved.bitmapData, let genericPixels = generic.bitmapData else {
        throw InvalidIcon("Cannot read resolved icon pixels")
    }
    let size = resolved.bytesPerRow * resolved.pixelsHigh
    try require(Data(bytes: resolvedPixels, count: size) != Data(bytes: genericPixels, count: size),
                "macOS resolved the generic application icon instead of the bundled artwork")
    if CommandLine.arguments.count == 4 {
        let evidence = URL(fileURLWithPath: CommandLine.arguments[3])
        try FileManager.default.createDirectory(at: evidence, withIntermediateDirectories: true)
        guard let png = resolved.representation(using: .png, properties: [:]) else {
            throw InvalidIcon("Cannot encode resolved icon evidence")
        }
        try png.write(to: evidence.appendingPathComponent("resolved-icon.png"))
    }
    print("PASS: \(app.path) → \(filename); source artwork matches, AppKit decodes it, macOS resolves a custom icon")
} catch {
    fputs("FAIL: \(error.localizedDescription)\n", stderr)
    exit(1)
}
