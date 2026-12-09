import 'package:flutter/foundation.dart';

/// In-memory visibility only. Neither revealing the buttons nor hiding them
/// authorizes any protected operation.
class ManagedEntryVisibility extends ChangeNotifier {
  final Stopwatch _clock = Stopwatch()..start();
  bool _revealed = false;
  bool _adminUnlocked = false;
  int _count = 0;
  Duration? _firstTap;
  Duration? _lastTap;
  int _generation = 0;

  VoidCallback? _adminAction;

  bool get visible => _revealed || _adminUnlocked;
  bool get isAdminUnlocked => _adminUnlocked;
  int get generation => _generation;

  // The dashboard owns all authentication and locking. The title bar only
  // dispatches a request to its currently mounted dashboard.
  void attachAdminAction(VoidCallback action) => _adminAction = action;

  void detachAdminAction(VoidCallback action) {
    if (_adminAction == action) _adminAction = null;
  }

  void requestAdminAction() {
    if (visible) _adminAction?.call();
  }

  @override
  void dispose() {
    _adminAction = null;
    super.dispose();
  }

  void _clearTaps() {
    _count = 0;
    _firstTap = null;
    _lastTap = null;
  }

  void versionTapped() => recordTap(_clock.elapsed);

  @visibleForTesting
  void recordTap(Duration now) {
    if (_adminUnlocked) {
      _clearTaps();
      return;
    }
    if (_lastTap == null ||
        now < _lastTap! ||
        now - _lastTap! > const Duration(milliseconds: 800) ||
        now - _firstTap! > const Duration(seconds: 4)) {
      _clearTaps();
    }
    _firstTap ??= now;
    _lastTap = now;
    if (++_count < 5) return;
    _clearTaps();
    _revealed = !_revealed;
    _generation++;
    notifyListeners();
  }

  // Called only after the existing native admin password verification.
  void adminUnlocked() {
    _clearTaps();
    _adminUnlocked = true;
    _revealed = true;
    _generation++;
    notifyListeners();
  }

  void reset({bool preserveAdmin = false}) {
    _clearTaps();
    if (preserveAdmin && _adminUnlocked) return;
    final wasVisible = visible;
    _revealed = false;
    _adminUnlocked = false;
    _generation++;
    if (wasVisible) notifyListeners();
  }
}
