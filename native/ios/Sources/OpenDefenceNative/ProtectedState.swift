import EnrollmentCore
import Foundation
import Security

final class ProtectedState: StateStorage {
  private let account: String

  init(account: String) {
    self.account = account
  }

  private var query: [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: "fi.opendefence.native",
      kSecAttrAccount as String: account,
    ]
  }

  func read() throws -> Data? {
    var lookup = query
    lookup[kSecReturnData as String] = true
    var item: CFTypeRef?
    let status = SecItemCopyMatching(lookup as CFDictionary, &item)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let data = item as? Data else {
      throw EnrollmentError.StorageUnavailable
    }
    return data
  }

  func write(data: Data) throws {
    let updated = [kSecValueData as String: data]
    let status = SecItemUpdate(query as CFDictionary, updated as CFDictionary)
    if status == errSecItemNotFound {
      var item = query
      item[kSecValueData as String] = data
      item[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
      guard SecItemAdd(item as CFDictionary, nil) == errSecSuccess else {
        throw EnrollmentError.StorageUnavailable
      }
    } else if status != errSecSuccess {
      throw EnrollmentError.StorageUnavailable
    }
  }

  func remove() throws {
    let status = SecItemDelete(query as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw EnrollmentError.StorageUnavailable
    }
  }
}
