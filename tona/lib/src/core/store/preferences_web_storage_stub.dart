final Map<String, String> _stubPreferencesLocalStorage = <String, String>{};
final Map<String, String> _stubPreferencesSessionStorage = <String, String>{};

/// Reads [key] from the VM test backing map for browser `window.sessionStorage`.
String? webPreferencesSessionStorageRead(String key) =>
    _stubPreferencesSessionStorage[key];

/// Writes [key] -> [value] into the VM test backing map for browser `window.sessionStorage`.
void webPreferencesSessionStorageWrite(String key, String value) {
  _stubPreferencesSessionStorage[key] = value;
}

/// Reads [key] from the VM test backing map for browser `window.localStorage`.
String? webPreferencesLocalStorageRead(String key) =>
    _stubPreferencesLocalStorage[key];

/// Writes [key] -> [value] into the VM test backing map for browser `window.localStorage`.
void webPreferencesLocalStorageWrite(String key, String value) {
  _stubPreferencesLocalStorage[key] = value;
}

/// Removes [key] from the VM test backing map for browser `window.localStorage`.
void webPreferencesLocalStorageRemove(String key) {
  _stubPreferencesLocalStorage.remove(key);
}

/// Clears all entries in the VM test backing map for browser `window.localStorage`.
void clearWebPreferencesLocalStorageStub() {
  _stubPreferencesLocalStorage.clear();
}
