// The "Nearwave" entry in the macOS Share menu, next to AirDrop.
//
// It hands the shared files to the Nearwave app and closes. The app opens (or comes to
// the front) with the files ready to send. Share extensions run sandboxed, so the list
// of files is left in ~/Library/Caches/local.nearwave/incoming, the one folder the
// extension's entitlements let it write to, where the app picks it up (src/handoff.rs).
import AppKit

@objc(ShareViewController)
class ShareViewController: NSViewController {
    override func loadView() {
        let label = NSTextField(labelWithString: "Opening Nearwave…")
        label.font = .systemFont(ofSize: 13, weight: .medium)
        label.translatesAutoresizingMaskIntoConstraints = false
        let view = NSView(frame: NSRect(x: 0, y: 0, width: 240, height: 64))
        view.addSubview(label)
        NSLayoutConstraint.activate([
            label.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            label.centerYAnchor.constraint(equalTo: view.centerYAnchor),
        ])
        self.view = view
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        sharedFiles { paths in
            if paths.isEmpty {
                self.finish(error: NSError(domain: "Nearwave", code: 1, userInfo: [
                    NSLocalizedDescriptionKey: "Nearwave can only send files.",
                ]))
            } else {
                self.openApp(with: paths)
            }
        }
    }

    /// The paths of the shared files, in the order they were shared.
    private func sharedFiles(done: @escaping ([String]) -> Void) {
        let items = (extensionContext?.inputItems as? [NSExtensionItem]) ?? []
        let providers = items.flatMap { $0.attachments ?? [] }
            .filter { $0.hasItemConformingToTypeIdentifier("public.file-url") }
        var found = [String?](repeating: nil, count: providers.count)
        let lock = NSLock()
        let group = DispatchGroup()
        for (i, provider) in providers.enumerated() {
            group.enter()
            provider.loadItem(forTypeIdentifier: "public.file-url", options: nil) { item, _ in
                var url = item as? URL
                if url == nil, let data = item as? Data {
                    url = URL(dataRepresentation: data, relativeTo: nil)
                }
                if let url, url.isFileURL {
                    lock.lock()
                    found[i] = url.path
                    lock.unlock()
                }
                group.leave()
            }
        }
        group.notify(queue: .main) { done(found.compactMap { $0 }) }
    }

    private func openApp(with paths: [String]) {
        do {
            try leaveList(paths)
        } catch {
            finish(error: error)
            return
        }
        // This extension sits in Nearwave.app/Contents/PlugIns/.
        let app = Bundle.main.bundleURL
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let config = NSWorkspace.OpenConfiguration()
        config.activates = true
        NSWorkspace.shared.openApplication(at: app, configuration: config) { _, error in
            DispatchQueue.main.async { self.finish(error: error) }
        }
    }

    /// Writes the paths, split by NUL, to a new `.paths` file in the app's incoming folder.
    private func leaveList(_ paths: [String]) throws {
        // In the sandbox, the home folder is the extension's container; this is the real one.
        guard let pw = getpwuid(getuid()), let home = pw.pointee.pw_dir else {
            throw NSError(domain: "Nearwave", code: 2, userInfo: [NSLocalizedDescriptionKey: "No home folder."])
        }
        let dir = URL(fileURLWithPath: String(cString: home))
            .appendingPathComponent("Library/Caches/local.nearwave/incoming", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let name = UUID().uuidString
        let temp = dir.appendingPathComponent(name + ".tmp")
        try Data(paths.joined(separator: "\0").utf8).write(to: temp)
        try FileManager.default.moveItem(at: temp, to: dir.appendingPathComponent(name + ".paths"))
    }

    private func finish(error: Error?) {
        if let error {
            extensionContext?.cancelRequest(withError: error)
        } else {
            extensionContext?.completeRequest(returningItems: nil, completionHandler: nil)
        }
    }
}
