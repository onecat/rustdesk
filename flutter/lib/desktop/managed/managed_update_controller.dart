import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter_hbb/models/platform_model.dart';

/// Shared by the public overview and the protected diagnostic page.
/// The existing native updater owns manifest validation and installation.
class ManagedUpdateController extends ChangeNotifier {
  Map<String, dynamic> _state = const {};
  bool _checking = false;
  bool _disposed = false;
  String _message = '';
  Future<bool>? _pendingLoad;

  Map<String, dynamic> get state => _state;
  bool get checking => _checking;
  String get result => _state['last_result']?.toString() ?? '';
  int? _number(String key) {
    final value = _state[key];
    return value is int && value >= 0 ? value : null;
  }

  int get _stamp {
    const maxMillis = 8640000000000000;
    final millis = _number('last_check_unix_ms');
    if (millis != null && millis > 0 && millis <= maxMillis) return millis;
    final seconds = _number('last_check_unix') ?? 0;
    return seconds <= maxMillis ~/ 1000 ? seconds * 1000 : 0;
  }

  int get currentBuild => _number('current_build') ?? 0;
  int? get availableBuild => _number('available_build');

  String get latestVersion {
    final version = _state['available_version']?.toString();
    return version == null || version.isEmpty ? '尚未获取' : version;
  }

  String get lastCheck {
    final stamp = _stamp;
    if (stamp <= 0) return '尚未检查';
    final t = DateTime.fromMillisecondsSinceEpoch(stamp).toLocal();
    String two(int n) => n.toString().padLeft(2, '0');
    return '${t.year}-${two(t.month)}-${two(t.day)} '
        '${two(t.hour)}:${two(t.minute)}:${two(t.second)}';
  }

  String get statusText {
    if (_checking) return '正在检查更新…';
    if (_message.isNotEmpty) return _message;
    // A successful upgrade may leave the previous build's install status on disk.
    // The running build is authoritative; do not announce that same build again.
    if (availableBuild != null && availableBuild! <= currentBuild &&
        result != 'check-failed') {
      return availableBuild! < currentBuild ? '无需更新' : '已是最新版本';
    }
    switch (result) {
      case 'checked':
        return (availableBuild ?? 0) > currentBuild ? '发现新版本' : '已检查';
      case 'up-to-date':
        return '已是最新版本';
      case 'rollout-wait':
        return '等待分批推送';
      case 'downloaded':
        return '已下载';
      case 'waiting-for-idle':
        return '已下载，等待空闲安装';
      case 'installing':
        return '正在安装';
      case 'install-success':
        return '升级程序已启动';
      case 'install-failed':
        return '安装失败';
      case 'check-failed':
        return '检查失败';
      case 'not-checked':
      case '':
        return '尚未检查';
      default:
        return '等待更新状态';
    }
  }

  bool get hasError => !_checking &&
      (_message.isNotEmpty || result == 'check-failed' ||
          (result == 'install-failed' && (availableBuild ?? 0) > currentBuild));

  Future<bool> load() async {
    if (_disposed) return false;
    final pending = _pendingLoad;
    if (pending != null) return await pending;
    final task = _read();
    _pendingLoad = task;
    try {
      return await task;
    } finally {
      _pendingLoad = null;
    }
  }

  Future<bool> _read() async {
    try {
      final raw = await bind.mainGetCommon(key: 'managed-update-state');
      final decoded = jsonDecode(raw);
      if (decoded is! Map<String, dynamic> || _disposed) return false;
      final before = _stamp;
      if (!mapEquals(_state, decoded)) {
        _state = decoded;
        if (_stamp > before) _message = '';
        notifyListeners();
      }
      return true;
    } catch (e) {
      debugPrint('Failed to load update state: $e');
      return false;
    }
  }

  Future<void> check() async {
    if (_checking || _disposed) return;
    _checking = true;
    _message = '';
    notifyListeners();
    try {
      // Read the real baseline immediately before queuing the native check.
      await load();
      if (_disposed) return;
      final before = _stamp;
      await bind.mainManagedCheckUpdate();
      // The FFI queues the request. Only native state proves a check happened.
      for (var i = 0; i < 90; i++) {
        await Future.delayed(const Duration(seconds: 1));
        if (_disposed) return;
        if (await load() && _stamp > before) return;
      }
      if (!_disposed) _message = '检查尚未完成，请稍后查看';
    } catch (e) {
      debugPrint('Failed to request update check: $e');
      if (!_disposed) _message = '检查请求失败，请稍后重试';
    } finally {
      if (!_disposed) {
        _checking = false;
        notifyListeners();
      }
    }
  }

  @override
  void dispose() {
    _disposed = true;
    super.dispose();
  }
}
