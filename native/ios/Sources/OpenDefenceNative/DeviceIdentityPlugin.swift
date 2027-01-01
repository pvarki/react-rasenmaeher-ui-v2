import Capacitor
import EnrollmentCore
import Foundation
import WebKit

/// The deployment list, and the device key and certificate of each deployment.
@objc(DeviceIdentityPlugin)
public class DeviceIdentityPlugin: CAPPlugin, CAPBridgedPlugin {
  public let identifier = "DeviceIdentityPlugin"
  public let jsName = "DeviceIdentity"
  public let pluginMethods: [CAPPluginMethod] = [
    CAPPluginMethod(name: "parseInvite", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "listDeployments", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "addDeployment", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "renameDeployment", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "selectDeployment", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "removeDeployment", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "prepareCsr", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "installChain", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "status", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "securityKeySetting", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "securityKey", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "clearSecurityKeySlot", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "adoptSecurityKeySlot", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "getSession", returnType: CAPPluginReturnPromise),
    CAPPluginMethod(name: "setSession", returnType: CAPPluginReturnPromise),
  ]
  private let store = Store.shared

  override public func load() {
    SecurityKey.shared.host = bridge?.viewController
    SecurityKey.shared.start()
  }

  @objc func parseInvite(_ call: CAPPluginCall) {
    call.answer {
      let invite = try parseEnrollmentInput(
        deploymentUrl: call.getString("deployment") ?? "", code: call.getString("code") ?? "")
      return [
        "origin": invite.bootstrapOrigin, "code": invite.code, "guidesOff": invite.guidesOff,
      ]
    }
  }

  @objc func listDeployments(_ call: CAPPluginCall) {
    call.answer {
      let list = try self.store.catalog.current()
      var result: [String: Any] = ["deployments": list.deployments.map(\.json)]
      if let selected = list.selected { result["selected"] = selected }
      return result
    }
  }

  @objc func addDeployment(_ call: CAPPluginCall) {
    call.answer {
      let list = try self.store.catalog.add(
        origin: try call.required("origin"), id: UUID().uuidString)
      return list.deployments.first { $0.id == list.selected }?.json
    }
  }

  @objc func renameDeployment(_ call: CAPPluginCall) {
    call.answer {
      _ = try self.store.catalog.rename(
        id: try call.required("id"), name: try call.required("name"))
      return nil
    }
  }

  @objc func selectDeployment(_ call: CAPPluginCall) {
    call.answer {
      _ = try self.store.catalog.select(id: call.getString("id"))
      return nil
    }
  }

  @objc func removeDeployment(_ call: CAPPluginCall) {
    call.answer {
      let id = try self.store.deployment(try call.required("id")).id
      let cleared = DispatchSemaphore(value: 0)
      DispatchQueue.main.async {
        // A website data store in use cannot be deleted. Close its browser first.
        (self.bridge?.plugin(withName: "DeploymentBrowser") as? DeploymentBrowserPlugin)?
          .closeFor(id)
        Task { @MainActor in
          await clearDeploymentData(id)
          cleared.signal()
        }
      }
      _ = cleared.wait(timeout: .now() + 10)
      try self.store.remove(id)
      return nil
    }
  }

  @objc func prepareCsr(_ call: CAPPluginCall) {
    call.answer {
      let prepared = try self.store.identity(try call.required("id"))
        .prepareCsr(
          commonName: try call.required("commonName"), rootPem: try call.required("rootPem"))
      return prepared.status.json.merging(["csrPem": prepared.csrPem]) { $1 }
    }
  }

  @objc func installChain(_ call: CAPPluginCall) {
    call.answer {
      let identity = try self.store.identity(try call.required("id"))
      let status = try identity.installChain(chainPem: try call.required("chainPem"))
      // A key on a security key gets the certificate in its slot, so the slot shows its
      // callsign and deployment even after this app loses its data.
      let credentials = try identity.credentials()
      if SecurityKey.isReference(credentials.keyReference),
        let leaf = credentials.certificateChain.first
      {
        try SecurityKey.shared.storeCertificate(credentials.keyReference, der: leaf)
      }
      return status.json
    }
  }

  @objc func status(_ call: CAPPluginCall) {
    call.answer {
      let identity = try self.store.identity(try call.required("id"))
      var result = try identity.status().json
      if let reference = try? identity.credentials().keyReference,
        SecurityKey.isReference(reference), !SecurityKey.shared.present(reference)
      {
        result["keyMissing"] = true
      }
      return result
    }
  }

  /// The security key slots of the deployments on this device, by key reference, with the id
  /// of each deployment. A slot counts also before approval and after expiry.
  private func slotsInUse() throws -> [String: String] {
    var used: [String: String] = [:]
    for deployment in try store.catalog.current().deployments {
      if let reference = try store.identity(deployment.id).keyReference(),
        SecurityKey.isReference(reference)
      {
        used[reference] = deployment.id
      }
    }
    return used
  }

  @objc func securityKeySetting(_ call: CAPPluginCall) {
    call.answer {
      if let enabled = call.getBool("enabled") {
        try SecurityKey.shared.setEnabled(enabled)
      }
      return ["enabled": PIVAccess.enabled]
    }
  }

  /// The plugged-in security key and its retired slots in use.
  @objc func securityKey(_ call: CAPPluginCall) {
    call.answer {
      guard SecurityKey.shared.attached() else { return ["present": false, "slots": []] }
      let inUse = try self.slotsInUse()
      let slots = try SecurityKey.shared.used().map { used -> [String: Any] in
        var slot: [String: Any] = ["slot": used.name, "inUse": inUse[used.reference] != nil]
        if let owner = inUse[used.reference] { slot["deployment"] = owner }
        // The placeholder certificate of a PIV key generation names itself, and an
        // attestation names no deployment.
        if let names = used.certificate.flatMap(certificateNames), names.subject != names.issuer,
          names.issuer != "Yubico PIV Attestation"
        {
          slot["callsign"] = names.subject
          slot["issuer"] = names.issuer
          slot["expired"] = names.notAfter < Date()
        }
        return slot
      }
      return ["present": true, "slots": slots]
    }
  }

  /// Clear a retired slot that no deployment on this device uses.
  @objc func clearSecurityKeySlot(_ call: CAPPluginCall) {
    call.answer {
      let reference = try SecurityKey.shared.reference(ofSlot: try call.required("slot"))
      guard try self.slotsInUse()[reference] == nil else { throw EnrollmentError.KeyUnavailable }
      try SecurityKey.shared.clear(reference, publicKey: nil)
      return nil
    }
  }

  /// Give an entry the key and the certificate in a slot that another device enrolled. The app
  /// writes no slot record, so removing the entry leaves the key on the security key.
  @objc func adoptSecurityKeySlot(_ call: CAPPluginCall) {
    call.answer {
      let identity = try self.store.identity(try call.required("id"))
      let reference = try SecurityKey.shared.reference(ofSlot: try call.required("slot"))
      guard try self.slotsInUse()[reference] == nil else { throw EnrollmentError.KeyUnavailable }
      let (publicKey, leaf) = try SecurityKey.shared.keyAndCertificate(reference)
      return try identity.adopt(
        keyReference: reference, keySecurity: .securityKey, publicKey: publicKey, leaf: leaf,
        intermediatesPem: try call.required("intermediatesPem"),
        rootPem: try call.required("rootPem")
      ).json
    }
  }

  @objc func getSession(_ call: CAPPluginCall) {
    call.answer {
      let data = try self.store.session(try call.required("id")).read()
      return data.flatMap { String(data: $0, encoding: .utf8) }.map { ["value": $0] } ?? [:]
    }
  }

  @objc func setSession(_ call: CAPPluginCall) {
    call.answer {
      let session = try self.store.session(try call.required("id"))
      if let value = call.getString("value") {
        try session.write(data: Data(value.utf8))
      } else {
        try session.remove()
      }
      return nil
    }
  }
}

extension Deployment {
  fileprivate var json: [String: Any] {
    ["id": id, "origin": origin, "name": name, "color": Int(color)]
  }
}

extension IdentityStatus {
  fileprivate var json: [String: Any] {
    var result: [String: Any] = [
      "phase": phase == .none ? "none" : phase == .csrReady ? "csrReady" : "ready"
    ]
    if let commonName { result["commonName"] = commonName }
    if let algorithm {
      result["algorithm"] =
        switch algorithm {
        case .rsa4096: "rsa4096"
        case .rsa2048: "rsa2048"
        case .ecdsaP384: "ecdsaP384"
        }
    }
    if let keySecurity {
      result["keySecurity"] =
        switch keySecurity {
        case .secureEnclave: "secureEnclave"
        case .strongBox: "strongBox"
        case .securityKey: "securityKey"
        case .tee: "tee"
        // The core rejects a key with unknown storage before it saves a status.
        case .software, .unverified: "software"
        }
    }
    if let notAfter { result["notAfter"] = Int(notAfter) }
    if adopted { result["adopted"] = true }
    return result
  }
}
