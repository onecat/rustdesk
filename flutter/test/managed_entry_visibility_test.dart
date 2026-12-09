import 'package:flutter_hbb/desktop/managed/managed_entry_visibility.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  late ManagedEntryVisibility entries;
  setUp(() => entries = ManagedEntryVisibility());
  tearDown(() => entries.dispose());

  void taps(int start, int count, {int gap = 500}) {
    for (var i = 0; i < count; i++) {
      entries.recordTap(Duration(milliseconds: start + i * gap));
    }
  }

  test('five taps reveal; another five hide without persistent state', () {
    expect(entries.visible, isFalse);
    taps(0, 4);
    expect(entries.visible, isFalse);
    taps(2000, 1);
    expect(entries.visible, isTrue);
    taps(3000, 5);
    expect(entries.visible, isFalse);
  });

  test('gap exceeding 800ms resets and boundary is inclusive', () {
    taps(0, 4);
    taps(2301, 1);
    expect(entries.visible, isFalse);
    taps(3101, 4, gap: 800);
    expect(entries.visible, isTrue);
  });

  test('admin keeps entry visible; lock resets tap state and generation', () {
    taps(0, 5);
    final generation = entries.generation;
    entries.adminUnlocked();
    expect(entries.generation, isNot(generation));
    taps(3000, 5);
    entries.reset(preserveAdmin: true);
    expect(entries.visible, isTrue);
    entries.reset();
    expect(entries.visible, isFalse);
    taps(6000, 4);
    expect(entries.visible, isFalse);
  });

  test('title bar dispatches only when visible and a dashboard is attached', () {
    var calls = 0;
    void action() { calls++; }
    entries.attachAdminAction(action);
    entries.requestAdminAction();
    expect(calls, 0);
    taps(0, 5);
    entries.requestAdminAction();
    expect(calls, 1);
    expect(entries.isAdminUnlocked, isFalse);
    entries.adminUnlocked();
    expect(entries.isAdminUnlocked, isTrue);
    entries.requestAdminAction();
    expect(calls, 2);
    entries.reset();
    expect(entries.isAdminUnlocked, isFalse);
    entries.requestAdminAction();
    expect(calls, 2);
    taps(3000, 5);
    entries.detachAdminAction(action);
    entries.requestAdminAction();
    expect(calls, 2);
  });

  test('revoking a revealed entry invalidates an outstanding verification', () {
    taps(0, 5);
    final generation = entries.generation;
    expect(entries.visible, isTrue);
    entries.reset();
    expect(entries.visible, isFalse);
    expect(entries.generation, isNot(generation));
    taps(3000, 5);
    expect(entries.visible, isTrue);
    expect(entries.generation, isNot(generation));
  });

  test('ordinary window hide discards partial clicks and stale requests', () {
    taps(0, 4);
    final generation = entries.generation;
    entries.reset(preserveAdmin: true);
    expect(entries.generation, isNot(generation));
    taps(2000, 1);
    expect(entries.visible, isFalse);
    taps(2500, 4);
    expect(entries.visible, isTrue);
    entries.reset(preserveAdmin: true);
    expect(entries.visible, isFalse);
  });
}
