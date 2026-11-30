import Foundation

// Lifecycle diagnostics contain state only, never screenshot pixels or OCR content.
enum StartupLog {
  static let url = FileManager.default.homeDirectoryForCurrentUser
    .appendingPathComponent("Library/Logs/Tacklume/startup.log")
  static func write(_ message: String) {
    let manager = FileManager.default
    try? manager.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    if let size = (try? manager.attributesOfItem(atPath: url.path)[.size]) as? NSNumber,
       size.intValue > 1_000_000 { try? Data().write(to: url) }
    if !manager.fileExists(atPath: url.path) { manager.createFile(atPath: url.path, contents: nil) }
    guard let handle = try? FileHandle(forWritingTo: url) else { return }
    defer { try? handle.close() }
    _ = try? handle.seekToEnd()
    try? handle.write(contentsOf: Data("\(Date()) pid=\(getpid()) \(message)\n".utf8))
  }
}
