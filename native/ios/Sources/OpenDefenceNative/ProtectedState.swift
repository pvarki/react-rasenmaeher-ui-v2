import EnrollmentCore
import Foundation
import Security

final class ProtectedState: StateStorage {
  private let account: String

  init(account: String) {
    self.account = account
  }

  private static let all: [String: Any] = [
    kSecClass as String: kSecClassGenericPassword,
    kSecAttrService as String: "fi.opendefence.native",
  ]

  private var query: [String: Any] {
    Self.all.merging([kSecAttrAccount as String: account]) { $1 }
  }

  /// The creation dates of all saved values. A value without a date counts as new.
  static func creationDates() throws -> [Date] {
    var lookup = all
    lookup[kSecMatchLimit as String] = kSecMatchLimitAll
    lookup[kSecReturnAttributes as String] = true
    var items: CFTypeRef?
    let status = SecItemCopyMatching(lookup as CFDictionary, &items)
    if status == errSecItemNotFound { return [] }
    guard status == errSecSuccess, let items = items as? [[String: Any]] else {
      throw EnrollmentError.StorageUnavailable
    }
    return items.map { $0[kSecAttrCreationDate as String] as? Date ?? .distantFuture }
  }

  static func removeAll() throws {
    let status = SecItemDelete(all as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw EnrollmentError.StorageUnavailable
    }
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
