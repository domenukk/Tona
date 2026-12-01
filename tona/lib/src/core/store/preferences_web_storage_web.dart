import 'dart:js_interop';

import 'package:flutter/foundation.dart' show debugPrint;

@JS('window.localStorage.getItem')
external JSString? _jsPrefsGetItem(JSString key);

@JS('window.localStorage.setItem')
external void _jsPrefsSetItem(JSString key, JSString value);

@JS('window.localStorage.removeItem')
external void _jsPrefsRemoveItem(JSString key);

@JS('window.localStorage.clear')
external void _jsPrefsClear();

@JS('window.sessionStorage.getItem')
external JSString? _jsSessionGetItem(JSString key);

@JS('window.sessionStorage.setItem')
external void _jsSessionSetItem(JSString key, JSString value);

/// Reads [key] from browser `window.sessionStorage` (per-tab isolation, survives reload).
String? webPreferencesSessionStorageRead(String key) {
  try {
    return _jsSessionGetItem(key.toJS)?.toDart;
  } on Object catch (err) {
    debugPrint('[PreferencesWebStorage] sessionStorage.getItem failed: $err');
    return null;
  }
}

/// Writes [key] -> [value] into browser `window.sessionStorage` (per-tab isolation).
void webPreferencesSessionStorageWrite(String key, String value) {
  try {
    _jsSessionSetItem(key.toJS, value.toJS);
  } on Object catch (err) {
    debugPrint('[PreferencesWebStorage] sessionStorage.setItem failed: $err');
  }
}

/// Reads [key] from browser `window.localStorage`.
String? webPreferencesLocalStorageRead(String key) {
  try {
    return _jsPrefsGetItem(key.toJS)?.toDart;
  } on Object catch (err) {
    debugPrint('[PreferencesWebStorage] localStorage.getItem failed: $err');
    return null;
  }
}

/// Writes [key] -> [value] into browser `window.localStorage`.
void webPreferencesLocalStorageWrite(String key, String value) {
  try {
    _jsPrefsSetItem(key.toJS, value.toJS);
  } on Object catch (err) {
    debugPrint('[PreferencesWebStorage] localStorage.setItem failed: $err');
  }
}

/// Removes [key] from browser `window.localStorage`.
void webPreferencesLocalStorageRemove(String key) {
  try {
    _jsPrefsRemoveItem(key.toJS);
  } on Object catch (err) {
    debugPrint('[PreferencesWebStorage] localStorage.removeItem failed: $err');
  }
}

/// Clears browser `window.localStorage`.
void clearWebPreferencesLocalStorageStub() {
  try {
    _jsPrefsClear();
  } on Object catch (err) {
    debugPrint('[PreferencesWebStorage] localStorage.clear failed: $err');
  }
}
