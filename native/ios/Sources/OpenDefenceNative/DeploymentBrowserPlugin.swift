import Capacitor
import EnrollmentCore
import UIKit
import WebKit

/// Shows deployment pages in a second web view. The bridge web view never loads them.
@objc(DeploymentBrowserPlugin)
public class DeploymentBrowserPlugin: CAPPlugin, CAPBridgedPlugin {
  public let identifier = "DeploymentBrowserPlugin"
  public let jsName = "DeploymentBrowser"
  public let pluginMethods: [CAPPluginMethod] = [
    CAPPluginMethod(name: "open", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "close", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "parseSignInLink", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "signIn", returnType: CAPPluginReturnPromise),
  ]
  private let store = Store.shared
  private var browser: DeploymentBrowser?
  /// The open browser signs with a key on a security key.
  private var onSecurityKey = false
  /// The open or signIn call of the browser until its first page is visible.
  private var pending: CAPPluginCall?
  /// Each open, signIn and close takes a new number. Only the newest may show a browser.
  private var generation = 0
  private let lock = NSLock()

  override public func load() {
    SecurityKey.shared.onRemoved { [weak self] in
      DispatchQueue.main.async {
        guard let self, let open = self.browser, self.onSecurityKey else { return }
        self.closed(open.deployment.id, "keyRemoved")
      }
    }
  }

  private func nextGeneration() -> Int {
    lock.withLock {
      generation += 1
      return generation
    }
  }

  @objc func open(_ call: CAPPluginCall) {
    let ticket = nextGeneration()
    call.attempt {
      let deployment = try self.store.deployment(try call.required("id"))
      let url = try call.required("url")
      let options = call.getObject("probe")
      let probeUrl = options.map { $0["url"] as? String ?? "" }
      // The plugin reads the deployment domain from its own saved list.
      guard
        ([url] + (probeUrl.map { [$0] } ?? [])).allSatisfy({
          isDeploymentUrl(origin: deployment.origin, url: $0)
        }), let entry = URL(string: url)
      else {
        throw PluginError(
          code: "InvalidUrl", message: "The URL is not inside the deployment domain.")
      }
      let expect = (options?["expect"] as? [String: Any] ?? [:]).compactMapValues { $0 as? String }
      // Resolve the call when the first page is visible. Reject it if the server does
      // not confirm the identity.
      try self.show(
        call, ticket, deployment, entry,
        probeUrl.flatMap(URL.init(string:)).map { Probe(url: $0, expect: expect) }, nil)
    }
  }

  @objc func close(_ call: CAPPluginCall) {
    _ = nextGeneration()
    DispatchQueue.main.async {
      self.destroy()
      call.resolve()
    }
  }

  @objc func parseSignInLink(_ call: CAPPluginCall) {
    call.answer {
      let (deployments, link) = try self.signInTargets(try call.required("link"))
      let parts = URLComponents(string: link.url)
      return [
        "ids": deployments.map(\.id),
        "host": (parts?.host ?? "") + (parts?.port.map { ":\($0)" } ?? ""),
      ]
    }
  }

  @objc func signIn(_ call: CAPPluginCall) {
    let ticket = nextGeneration()
    call.attempt {
      // Check the link again. The first check was for the confirmation text only.
      let (deployments, link) = try self.signInTargets(try call.required("link"))
      let id = try call.required("id")
      guard let deployment = deployments.first(where: { $0.id == id }) else {
        throw EnrollmentError.InvalidSignInLink
      }
      guard let entry = URL(string: link.url) else {
        throw PluginError(code: "InvalidUrl", message: "The sign-in URL is not valid.")
      }
      try self.show(call, ticket, deployment, entry, nil, link)
    }
  }

  /// Close the browser of a deployment that the user removes. Call it on the main thread.
  @MainActor func closeFor(_ id: String) {
    // Also stop a browser of this deployment that is not visible yet.
    _ = nextGeneration()
    if browser?.deployment.id == id { destroy() }
  }

  /// The entries of the deployment that the link belongs to. A device can have several.
  private func signInTargets(_ link: String) throws -> ([Deployment], SignInLink) {
    let deployments = try store.catalog.current().deployments
    let parsed = try EnrollmentCore.parseSignInLink(
      link: link, origins: Array(Set(deployments.map(\.origin))))
    return (deployments.filter { $0.origin == parsed.origin }, parsed)
  }

  private func show(
    _ call: CAPPluginCall, _ ticket: Int, _ deployment: Deployment, _ entry: URL,
    _ probe: Probe?, _ signIn: SignInLink?
  ) throws {
    // The website data store of a deployment is named by its id. Never fall back to the default store.
    guard let uuid = UUID(uuidString: deployment.id) else {
      throw PluginError(
        code: "UnknownDeployment", message: "The app does not know this deployment.")
    }
    let credentials = try store.identity(deployment.id).credentials()
    let identity = try BrowserIdentity(credentials, keys: store.keys(deployment.id))
    let barLabel = call.getString("barLabel") ?? "Deployments"
    DispatchQueue.main.async {
      // A newer open, signIn or close came while the key was loading.
      guard self.lock.withLock({ self.generation }) == ticket else {
        call.reject("The deployment browser closed.", "Closed")
        return
      }
      self.destroy()
      let browser = DeploymentBrowser(
        deployment: deployment, dataStore: WKWebsiteDataStore(forIdentifier: uuid),
        identity: identity, entry: entry, probe: probe, signIn: signIn, barLabel: barLabel,
        onReady: {
          self.pending = nil
          call.resolve()
        },
        onFailure: {
          self.pending = nil
          self.destroy()
          call.reject(
            "The deployment did not confirm the identity of this device.", "IdentityFailed")
        },
        onSignInEnd: { target in
          // Give the result to the client app. An https URL opens only as a universal link first.
          Task { @MainActor in
            if target.scheme == "https",
              await UIApplication.shared.open(target, options: [.universalLinksOnly: true])
            {
              return
            }
            await UIApplication.shared.open(target)
          }
          self.closed(deployment.id, "signInEnd")
        },
        openDeployments: { self.closed(deployment.id, "deployments") })
      guard let host = self.bridge?.viewController else {
        call.reject("The app has no window.", "NativeFailure")
        return
      }
      host.addChild(browser)
      browser.view.frame = host.view.bounds
      browser.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
      host.view.addSubview(browser.view)
      browser.didMove(toParent: host)
      self.browser = browser
      self.onSecurityKey = SecurityKey.isReference(credentials.keyReference)
      self.pending = call
    }
  }

  @MainActor private func closed(_ id: String, _ reason: String) {
    destroy()
    notifyListeners("closed", data: ["id": id, "reason": reason])
  }

  @MainActor private func destroy() {
    pending?.reject("The deployment browser closed.", "Closed")
    pending = nil
    browser?.destroy()
    browser = nil
  }
}
