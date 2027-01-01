import Capacitor
import EnrollmentCore
import Foundation
import UIKit

/// A failure that the Rust core does not know. The web UI reads the code.
struct PluginError: Error {
  let code: String
  let message: String
}

/// The saved state of the app. The plugin classes share one instance.
final class Store: @unchecked Sendable {
  static let shared: Store = {
    forgetPreviousInstall()
    return Store()
  }()

  let catalog = ProfileCatalog(storage: ProtectedState(account: "deployments"))
  private var identities: [String: Identity] = [:]
  private let lock = NSLock()

  /// The plugins use only an id from the saved list for a key tag or a storage name.
  func deployment(_ id: String) throws -> Deployment {
    guard let found = try catalog.current().deployments.first(where: { $0.id == id }) else {
      throw PluginError(
        code: "UnknownDeployment", message: "The app does not know this deployment.")
    }
    return found
  }

  private static let keyPrefix = "fi.opendefence.native.client."

  func keys(_ id: String) -> DeviceKeys {
    DeviceKeys(reference: Store.keyPrefix + id)
  }

  func identity(_ id: String) throws -> Identity {
    let id = try deployment(id).id
    lock.lock()
    defer { lock.unlock() }
    if let known = identities[id] { return known }
    let made = Identity(storage: ProtectedState(account: "identity-\(id)"), keys: keys(id))
    identities[id] = made
    return made
  }

  func session(_ id: String) throws -> ProtectedState {
    ProtectedState(account: "session-\(try deployment(id).id)")
  }

  func remove(_ id: String) throws {
    try identity(id).remove()
    try session(id).remove()
    _ = try catalog.remove(id: id)
    lock.lock()
    identities[id] = nil
    lock.unlock()
  }

  /// iOS keeps keychain items after the user removes the app. Remove the items of an earlier
  /// install once, before the first read.
  private static func forgetPreviousInstall() {
    let checked = "fi.opendefence.native.keychainChecked"
    guard !UserDefaults.standard.bool(forKey: checked),
      let installed = try? FileManager.default.attributesOfItem(atPath: NSHomeDirectory())[
        .creationDate] as? Date,
      let saved = try? ProtectedState.creationDates()
    else { return }
    // An upgrade keeps the app container, thus its items are newer than the container.
    // Without saved values, no deployment uses a key.
    if saved.isEmpty || saved.contains(where: { $0 < installed }) {
      do {
        guard PIVAccess.setEnabled(false) else { return }
        try ProtectedState.removeAll()
        for reference in try DeviceKeys.references(prefix: keyPrefix) {
          try DeviceKeys(reference: reference).remove()
        }
      } catch {
        return
      }
    }
    UserDefaults.standard.set(true, forKey: checked)
  }
}

extension Deployment {
  var label: String { name.isEmpty ? URL(string: origin)?.host ?? origin : name }

  /// The deployment colour, 0xRRGGBB.
  var uiColor: UIColor {
    UIColor(
      red: CGFloat(color >> 16 & 0xFF) / 255, green: CGFloat(color >> 8 & 0xFF) / 255,
      blue: CGFloat(color & 0xFF) / 255, alpha: 1)
  }
}

// A key in a security chip can take many seconds. Keep this work off the main thread and the bridge.
private let worker = DispatchQueue(label: "fi.opendefence.native.worker")

extension CAPPluginCall {
  /// Run the work on the worker queue. Reject the call if the work fails.
  func attempt(_ work: @escaping () throws -> Void) {
    worker.async {
      do {
        try work()
      } catch let error as EnrollmentError {
        self.reject(enrollmentErrorMessage(error: error), String(describing: error))
      } catch let error as PluginError {
        self.reject(error.message, error.code)
      } catch {
        self.reject("The app could not complete the operation.", "NativeFailure")
      }
    }
  }

  /// Run the work on the worker queue. Resolve the call with its result.
  func answer(_ work: @escaping () throws -> [String: Any]?) {
    attempt {
      if let result = try work() { self.resolve(result) } else { self.resolve() }
    }
  }

  func required(_ name: String) throws -> String {
    guard let value = getString(name) else {
      throw PluginError(code: "InvalidArgument", message: "The call needs \"\(name)\".")
    }
    return value
  }
}
