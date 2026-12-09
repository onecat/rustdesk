import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/desktop/pages/connection_page.dart';
import 'package:flutter_hbb/desktop/managed/managed_diagnostics_page.dart';
import 'package:flutter_hbb/desktop/managed/managed_lan_page.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'managed_update_controller.dart';
import 'managed_ui_style.dart';
import 'managed_entry_visibility.dart';
import 'package:window_manager/window_manager.dart';

class ManagedDashboardPage extends StatefulWidget {
  const ManagedDashboardPage({Key? key, this.managedEntries}) : super(key: key);

  final ManagedEntryVisibility? managedEntries;

  @override
  State<ManagedDashboardPage> createState() => _ManagedDashboardPageState();
}

class _ManagedDashboardPageState extends State<ManagedDashboardPage>
    with WidgetsBindingObserver, WindowListener {
  Timer? _systemTimer;
  Timer? _visibleRefreshTimer;
  int _visibleRefreshGeneration = 0;
  bool _systemRefreshBusy = false;
  bool _ipRefreshBusy = false;
  Timer? _adminLockTimer;
  Timer? _securityTimer;

  static const Duration _adminIdleTimeout = Duration(minutes: 10);
  final TextEditingController _managedTargetController = TextEditingController();
  bool _managedLaunchBusy = false;

  bool _adminUnlocked = false;
  late final ManagedEntryVisibility _managedEntries =
      widget.managedEntries ?? ManagedEntryVisibility();
  bool _unlockDialogOpen = false;
  int _tabIndex = 0;
  bool _passwordRefreshBusy = false;
  final _updates = ManagedUpdateController();
  bool? _serviceRunning;
  bool? _lanDiscoveryEnabled;
  bool _runtimeRefreshBusy = false;

  String _version = '';
  String _build = '';
  String _computerName = '';
  String _userName = '';
  String _windowsVersion = '';
  String _ip = '';

  String _cpuBrand = '';
  double _cpuUsage = 0;
  int _memoryTotalBytes = 0;
  int _memoryUsedBytes = 0;
  int _diskTotalBytes = 0;
  int _diskAvailableBytes = 0;
  int _uptimeSeconds = 0;
  final Stopwatch _refreshClock = Stopwatch()..start();
  Duration? _lastDiskRefresh;
  Duration? _lastDiskAttempt;

  @override
  void initState() {
    super.initState();
    _managedEntries.addListener(_onEntryVisibilityChanged);
    windowManager.setTitle('CatDesk');
    if (Platform.isWindows) windowManager.addListener(this);
    WidgetsBinding.instance.addObserver(this);
    gFFI.serverModel.addListener(_onServerModelChanged);
    _loadStaticInfo();
    _updates.addListener(_onUpdateState);
    managedMainWindowShown.addListener(_scheduleVisibleRefresh);
    _scheduleVisibleRefresh();
    _systemTimer = Timer.periodic(const Duration(seconds: 10), (_) {
      unawaited(_refreshDashboard());
    });
    _securityTimer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (_adminUnlocked && bind.mainIsWindowsSessionLocked()) {
        _lock();
      }
    });
  }

  void _onEntryVisibilityChanged() {
    if (mounted) setState(() {});
  }

  void _onUpdateState() {
    if (mounted) setState(() {});
  }

  Future<void> _refreshRuntime() async {
    if (_runtimeRefreshBusy || !mounted) return;
    _runtimeRefreshBusy = true;
    try {
      if (!mounted) return;
      final service = await bind.mainGetCommon(key: 'managed-service-running');
      final lan = await bind.mainGetOption(key: 'enable-lan-discovery');
      if (!mounted) return;
      final running = service == 'true' ? true : service == 'false' ? false : null;
      final discovery = lan == 'Y' ? true : lan == 'N' ? false : null;
      if (_serviceRunning != running || _lanDiscoveryEnabled != discovery) {
        setState(() {
          _serviceRunning = running;
          _lanDiscoveryEnabled = discovery;
        });
      }
      await _updates.load();
    } catch (e) {
      debugPrint('Failed to refresh CatDesk runtime state: $e');
    } finally {
      _runtimeRefreshBusy = false;
    }
  }

  void _onServerModelChanged() {
    if (mounted) {
      setState(() {});
    }
  }

  @override
  void dispose() {
    if (Platform.isWindows) windowManager.removeListener(this);
    WidgetsBinding.instance.removeObserver(this);
    gFFI.serverModel.removeListener(_onServerModelChanged);
    _systemTimer?.cancel();
    _visibleRefreshGeneration++;
    _visibleRefreshTimer?.cancel();
    managedMainWindowShown.removeListener(_scheduleVisibleRefresh);
    _adminLockTimer?.cancel();
    _securityTimer?.cancel();
    _managedTargetController.dispose();
    _updates.removeListener(_onUpdateState);
    _updates.dispose();
    _managedEntries.removeListener(_onEntryVisibilityChanged);
    if (widget.managedEntries == null) _managedEntries.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    super.didChangeAppLifecycleState(state);
    if (state == AppLifecycleState.resumed) {
      _scheduleVisibleRefresh();
    }
  }

  void _syncWindowMode() {
    if (Platform.isWindows && mounted) {
      unawaited(configureCatDeskMainWindow(
        management: _adminUnlocked, restoreSavedPosition: false));
    }
  }

  @override
  void onWindowClose() {
    // The main-window owner normally handles this; also support a standalone
    // dashboard without an injected controller.
    if (widget.managedEntries == null) {
      _managedEntries.reset(preserveAdmin: true);
    }
  }

  @override
  void onWindowRestore() {
    // A session/idle lock can happen while minimized. Apply the current
    // mode when restored, rather than moving the minimized native window.
    _syncWindowMode();
    _scheduleVisibleRefresh();
  }

  @override
  void onWindowFocus() {
    _scheduleVisibleRefresh();
  }

  // Coalesce restore/focus/resumed/show notifications. A single delayed retry
  // covers a native visibility transition; no additional periodic timer.
  void _scheduleVisibleRefresh() {
    if (!mounted) return;
    final generation = ++_visibleRefreshGeneration;
    _visibleRefreshTimer?.cancel();
    _visibleRefreshTimer = Timer(const Duration(milliseconds: 100), () async {
      if (!mounted || generation != _visibleRefreshGeneration) return;
      final visible = await _shouldRefresh();
      if (!mounted || generation != _visibleRefreshGeneration) return;
      if (!visible) {
        _visibleRefreshTimer = Timer(const Duration(milliseconds: 250), () {
          if (mounted && generation == _visibleRefreshGeneration) {
            unawaited(_refreshDashboard());
          }
        });
        return;
      }
      await _refreshDashboard(visibilityChecked: true);
    });
  }

  Future<void> _refreshDashboard({bool visibilityChecked = false}) async {
    if (!mounted) return;
    if (!visibilityChecked && !await _shouldRefresh()) return;
    if (!mounted) return;
    // Independent busy guards: a slow runtime/IPC query must not prevent
    // the next system or IP refresh. No new periodic timers.
    await Future.wait([_refreshIp(), _refreshSystemInfo(), _refreshRuntime()]);
  }

  void _recordAdminActivity() {
    if (!_adminUnlocked) return;
    _adminLockTimer?.cancel();
    _adminLockTimer = Timer(_adminIdleTimeout, () {
      if (mounted && _adminUnlocked) {
        _lock();
      }
    });
  }

  Future<bool> _shouldRefresh() async {
    try {
      return await windowManager.isVisible() && !await windowManager.isMinimized();
    } catch (_) {
      return true;
    }
  }

  Future<void> _loadStaticInfo() async {
    final version = await bind.mainGetCommon(key: 'managed-version');
    final build = await bind.mainGetCommon(key: 'managed-build');
    final windowsVersion =
        await bind.mainGetCommon(key: 'managed-windows-version');
    if (!mounted) return;
    setState(() {
      _computerName = Platform.localHostname;
      _userName =
          Platform.environment['USERNAME'] ?? Platform.environment['USER'] ?? '--';
      _windowsVersion = windowsVersion.isEmpty
          ? Platform.operatingSystemVersion
          : windowsVersion;
      _version = version;
      _build = build;
    });
  }

  bool _isPrivateIpv4(InternetAddress address) {
    final bytes = address.rawAddress;
    if (bytes.length != 4) return false;
    return bytes[0] == 10 ||
        (bytes[0] == 172 && bytes[1] >= 16 && bytes[1] <= 31) ||
        (bytes[0] == 192 && bytes[1] == 168);
  }

  int _ipScore(NetworkInterface interface, InternetAddress address) {
    final name = interface.name.toLowerCase();
    var score = _isPrivateIpv4(address) ? 50 : 0;
    if (name.contains('wi-fi') ||
        name.contains('wifi') ||
        name.contains('wlan') ||
        name.contains('ethernet')) {
      score += 100;
    }
    if (name.contains('virtual') ||
        name.contains('vmware') ||
        name.contains('vbox') ||
        name.contains('hyper-v') ||
        name.contains('vethernet') ||
        name.contains('docker') ||
        name.contains('wsl') ||
        name.contains('tailscale') ||
        name.contains('zerotier') ||
        name.contains('bluetooth')) {
      score -= 100;
    }
    return score;
  }

  Future<void> _refreshIp() async {
    if (!mounted || _ipRefreshBusy) return;
    _ipRefreshBusy = true;
    try {
      if (!mounted) return;
      final interfaces = await NetworkInterface.list(
        type: InternetAddressType.IPv4,
        includeLoopback: false,
        includeLinkLocal: false,
      );
      final candidates = <MapEntry<int, String>>[];
      for (final interface in interfaces) {
        for (final address in interface.addresses) {
          if (address.type != InternetAddressType.IPv4 ||
              address.isLoopback ||
              address.isLinkLocal ||
              address.address == '0.0.0.0') {
            continue;
          }
          candidates.add(MapEntry(_ipScore(interface, address), address.address));
        }
      }
      candidates.sort((a, b) {
        final score = b.key.compareTo(a.key);
        return score != 0 ? score : a.value.compareTo(b.value);
      });
      final value = candidates.isEmpty ? '' : candidates.first.value;
      if (mounted && value != _ip) {
        setState(() => _ip = value);
      }
    } catch (e) {
      debugPrint('Failed to enumerate Cat dashboard IPv4: ' + e.toString());
    } finally {
      _ipRefreshBusy = false;
    }
  }

  Future<void> _refreshSystemInfo() async {
    if (!mounted || _systemRefreshBusy) return;
    _systemRefreshBusy = true;
    try {
      if (!mounted) return;
      final now = _refreshClock.elapsed;
      final refreshDisk =
          (_lastDiskRefresh == null ||
              now - _lastDiskRefresh! >= const Duration(seconds: 60)) &&
          (_lastDiskAttempt == null ||
              now - _lastDiskAttempt! >= const Duration(seconds: 60));
      if (refreshDisk) _lastDiskAttempt = now;
      final raw = await bind.mainGetCommon(
        key: refreshDisk
            ? 'managed-system-info-with-disk'
            : 'managed-system-info',
      );
      if (raw.isEmpty) return;
      final decoded = jsonDecode(raw);
      if (decoded is! Map<String, dynamic> || !mounted) return;

      setState(() {
        _cpuUsage = (decoded['cpu_usage'] as num?)?.toDouble() ?? _cpuUsage;
        final brand = decoded['cpu_brand']?.toString() ?? '';
        if (brand.isNotEmpty) _cpuBrand = brand;
        _memoryTotalBytes =
            (decoded['memory_total'] as num?)?.toInt() ?? _memoryTotalBytes;
        _memoryUsedBytes =
            (decoded['memory_used'] as num?)?.toInt() ?? _memoryUsedBytes;
        _uptimeSeconds =
            (decoded['uptime'] as num?)?.toInt() ?? _uptimeSeconds;
        final diskTotal = (decoded['disk_total'] as num?)?.toInt();
        final diskAvailable = (decoded['disk_available'] as num?)?.toInt();
        if (diskTotal != null && diskAvailable != null &&
            diskTotal > 0 && diskAvailable >= 0 && diskAvailable <= diskTotal) {
          _diskTotalBytes = diskTotal;
          _diskAvailableBytes = diskAvailable;
          // The native reply identifies a genuinely successful fresh read.
          if (refreshDisk && decoded['disk_refreshed'] == true) {
            _lastDiskRefresh = _refreshClock.elapsed;
          }
        }
      });
    } catch (e) {
      debugPrint('Failed to refresh Cat dashboard system info: ' + e.toString());
    } finally {
      _systemRefreshBusy = false;
    }
  }

  String _formatMemory(int bytes) {
    return _formatBytes(bytes);
  }

  String _formatBytes(int bytes) {
    if (bytes <= 0) return '--';
    final gib = bytes / 1024 / 1024 / 1024;
    return gib.toStringAsFixed(gib >= 10 ? 1 : 2) + ' GB';
  }

  String _formatUptime(int seconds) {
    if (seconds <= 0) return '--';
    final days = seconds ~/ 86400;
    final hours = (seconds % 86400) ~/ 3600;
    final minutes = (seconds % 3600) ~/ 60;
    if (days > 0) return days.toString() + '天 ' + hours.toString() + '小时';
    if (hours > 0) {
      return hours.toString() + '小时 ' + minutes.toString() + '分钟';
    }
    return minutes.toString() + '分钟';
  }

  double _percent(int used, int total) {
    if (total <= 0) return 0;
    return (used / total * 100).clamp(0, 100).toDouble();
  }

  Future<void> _copy(String value) async {
    if (value.isEmpty) return;
    await Clipboard.setData(ClipboardData(text: value));
    showToast(translate('Copied'));
  }

  Future<void> _refreshAccessPassword() async {
    if (_passwordRefreshBusy) return;
    setState(() => _passwordRefreshBusy = true);
    final before = gFFI.serverModel.actualTemporaryPassword;
    try {
      await bind.mainUpdateTemporaryPassword();
      for (var i = 0; i < 20; i++) {
        if (!mounted) return;
        await Future.delayed(const Duration(milliseconds: 250));
        if (!mounted) return;
        final now = gFFI.serverModel.actualTemporaryPassword;
        if (now.isNotEmpty && now != before) return;
      }
      if (mounted) showToast('随机密码尚未刷新，请稍后重试');
    } catch (_) {
      if (mounted) showToast('随机密码刷新失败，请稍后重试');
    } finally {
      if (mounted) setState(() => _passwordRefreshBusy = false);
    }
  }

  Future<void> _unlock({int initialTab = 1}) async {
    if (_unlockDialogOpen || !_managedEntries.visible || _adminUnlocked) return;
    _unlockDialogOpen = true;
    final entryGeneration = _managedEntries.generation;
    final controller = TextEditingController();
    var errorText = '';
    var busy = false;
    try {
      await showDialog<void>(
      context: context,
      builder: (dialogContext) {
        return StatefulBuilder(
          builder: (context, setDialogState) {
            Future<void> submit() async {
              if (controller.text.isEmpty || busy) return;
              setDialogState(() {
                busy = true;
                errorText = '';
              });
              final ok = await bind.mainVerifyManagedAdminPassword(
                  password: controller.text);
              if (!ok) {
                await Future.delayed(const Duration(milliseconds: 500));
                if (dialogContext.mounted) {
                  setDialogState(() {
                    busy = false;
                    errorText = '密码错误';
                  });
                }
                return;
              }
              // A hide/lock or dismissed dialog during native verification
              // must not resurrect a hidden entry or unlock a stale window.
              if (!mounted || !dialogContext.mounted) return;
              if (!_managedEntries.visible ||
                  _managedEntries.generation != entryGeneration) {
                Navigator.of(dialogContext).pop();
                return;
              }
              setState(() {
                _adminUnlocked = true;
                _tabIndex = initialTab;
              });
              _managedEntries.adminUnlocked();
              _recordAdminActivity();
              Navigator.of(dialogContext).pop();
              _syncWindowMode();
            }

            return AlertDialog(
              title: const Row(
                children: [
                  Icon(Icons.lock_open_rounded),
                  SizedBox(width: 10),
                  Text('管理模式验证'),
                ],
              ),
              content: SizedBox(
                width: 360,
                child: TextField(
                  controller: controller,
                  obscureText: true,
                  autofocus: true,
                  enabled: !busy,
                  onSubmitted: (_) => submit(),
                  decoration: InputDecoration(
                    labelText: '管理密码',
                    hintText: '输入管理密码以解锁',
                    errorText: errorText.isEmpty ? null : errorText,
                  ),
                ),
              ),
              actions: [
                TextButton(
                  onPressed:
                      busy ? null : () => Navigator.of(dialogContext).pop(),
                  child: const Text('取消'),
                ),
                FilledButton.icon(
                  onPressed: busy ? null : submit,
                  icon: busy
                      ? const SizedBox(
                          width: 14,
                          height: 14,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Icon(Icons.lock_open_rounded, size: 18),
                  label: const Text('解锁'),
                ),
              ],
            );
          },
        );
      },
      );
    } finally {
      _unlockDialogOpen = false;
      controller.dispose();
    }
  }

  void _lock() {
    _adminLockTimer?.cancel();
    _adminLockTimer = null;
    _managedTargetController.clear();
    if (!mounted) return;
    setState(() {
      _adminUnlocked = false;
      _tabIndex = 0;
      _managedLaunchBusy = false;
    });
    _managedEntries.reset();
    _syncWindowMode();
  }

  Future<void> _launchManagedTool({
    required bool fileTransfer,
    required bool terminal,
  }) async {
    final id = _managedTargetController.text.trim();
    if (!_adminUnlocked || id.isEmpty || _managedLaunchBusy) return;
    _recordAdminActivity();
    setState(() => _managedLaunchBusy = true);
    try {
      await connect(
        context,
        id,
        isFileTransfer: fileTransfer,
        isTerminal: terminal,
      );
    } catch (e) {
      debugPrint('Failed to launch Cat managed tool: ' + e.toString());
      if (mounted) {
        showToast(translate('Failed'));
      }
    } finally {
      if (mounted) {
        setState(() => _managedLaunchBusy = false);
      }
    }
  }

  Widget _managedToolLauncher({
    required IconData icon,
    required String buttonText,
    required bool fileTransfer,
    required bool terminal,
  }) {
    final input = SizedBox(
      height: managedConnectionControlHeight,
      child: TextField(
        controller: _managedTargetController,
        enabled: !_managedLaunchBusy,
        autocorrect: false,
        enableSuggestions: false,
        keyboardType: TextInputType.visiblePassword,
        style: const TextStyle(fontSize: 14, height: 1.2),
        textAlignVertical: TextAlignVertical.center,
        decoration: managedConnectionInputDecoration(context),
        onChanged: (_) {
          _recordAdminActivity();
          setState(() {});
        },
        onSubmitted: (_) => _launchManagedTool(
            fileTransfer: fileTransfer, terminal: terminal),
      ),
    );
    final action = SizedBox(
      width: 112, height: managedConnectionControlHeight,
      child: FilledButton.icon(
        style: managedConnectionButtonStyle(context),
        onPressed: _managedLaunchBusy ||
                _managedTargetController.text.trim().isEmpty
            ? null : () => _launchManagedTool(
                fileTransfer: fileTransfer, terminal: terminal),
        icon: _managedLaunchBusy
            ? const SizedBox(width: 15, height: 15,
                child: CircularProgressIndicator(strokeWidth: 2))
            : Icon(icon, size: 16),
        label: Text(buttonText),
      ),
    );
    return SingleChildScrollView(
      padding: const EdgeInsets.all(16),
      child: Container(
        decoration: managedCardDecoration(context),
        padding: const EdgeInsets.all(14),
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          const Text('连接远程设备', style: TextStyle(
            fontSize: 16, fontWeight: FontWeight.w600)),
          const SizedBox(height: 10),
          LayoutBuilder(builder: (context, constraints) {
            if (constraints.maxWidth < 300) {
              return Column(crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [input, const SizedBox(height: 8),
                  Align(alignment: Alignment.centerRight, child: action)]);
            }
            return Row(children: [
              Expanded(child: input), const SizedBox(width: 8), action,
            ]);
          }),
        ]),
      ),
    );
  }

  Widget _managedAdminContent() {
    switch (_tabIndex) {
      case 1:
        return const ConnectionPage(managedPresentation: true);
      case 2:
        return _managedToolLauncher(
          icon: Icons.folder_copy_outlined,
          buttonText: '文件传输',
          fileTransfer: true,
          terminal: false,
        );
      case 3:
        return _managedToolLauncher(
          icon: Icons.terminal_rounded,
          buttonText: '打开终端',
          fileTransfer: false,
          terminal: true,
        );
      case 4:
        return const ManagedLanPage();
      case 5:
        return ManagedDiagnosticsPage(updateController: _updates);
      default:
        return _dashboard(context);
    }
  }

  Color get _pageColor => Theme.of(context).brightness == Brightness.dark
      ? const Color(0xFF171C24)
      : const Color(0xFFF0F4F8);
  Color get _cardColor => managedSurface(context);
  Color get _lineColor => managedBorder(context);
  Color get _mutedColor =>
      Theme.of(context).colorScheme.onSurface.withOpacity(0.68);
  Color get _accent => MyTheme.accent;

  Widget _card(BuildContext context, String title, IconData icon, Widget child) {
    return Card(
      color: _cardColor,
      surfaceTintColor: Colors.transparent,
      elevation: 0,
      margin: EdgeInsets.zero,
      shape: RoundedRectangleBorder(
        side: BorderSide(color: _lineColor),
        borderRadius: BorderRadius.circular(12),
      ),
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(children: [
              Container(
                width: 28, height: 28,
                decoration: BoxDecoration(
                  color: _accent.withOpacity(0.10),
                  borderRadius: BorderRadius.circular(9),
                ),
                child: Icon(icon, size: 18, color: _accent),
              ),
              const SizedBox(width: 10),
              Text(title, style: const TextStyle(
                fontSize: 16, fontWeight: FontWeight.w600, height: 1.2)),
            ]),
            const SizedBox(height: 8),
            child,
          ],
        ),
      ),
    );
  }

  Widget _row(String label, String value,
      {bool emphasize = false, Widget? status}) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(width: 92, child: Text(label, style: TextStyle(
            fontSize: 13, height: 1.35, color: _mutedColor))),
          const SizedBox(width: 8),
          Expanded(child: status ?? Text(value.isEmpty ? '—' : value,
            style: TextStyle(fontSize: 13, height: 1.35,
              fontWeight: emphasize ? FontWeight.w600 : FontWeight.w400),
            softWrap: true)),
        ],
      ),
    );
  }

  Widget _stateLabel(String value, bool? ok) {
    final color = ok == true
        ? (Theme.of(context).brightness == Brightness.dark
            ? const Color(0xFF63D39B) : const Color(0xFF168653))
        : ok == false ? Theme.of(context).colorScheme.error : _mutedColor;
    return Row(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.center,
      children: [
        Icon(Icons.circle, color: color, size: 8),
        const SizedBox(width: 6),
        Flexible(child: Text(value, style: TextStyle(
          fontSize: 13, height: 1.35, fontWeight: FontWeight.w500, color: color))),
      ],
    );
  }

  Widget _accessField(String label, String value,
      {bool large = false, bool rotate = false, bool compact = false}) {
    final field = Container(
      padding: const EdgeInsets.only(left: 10, right: 3),
      constraints: const BoxConstraints(minHeight: 32),
      decoration: BoxDecoration(
        color: _accent.withOpacity(0.075),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Row(children: [
        Expanded(child: Text(value.isEmpty ? '—' : value,
          maxLines: 1, overflow: TextOverflow.ellipsis,
          style: TextStyle(fontSize: large ? 20 : 13, height: 1.2,
            fontWeight: large ? FontWeight.w700 : FontWeight.w500))),
        if (rotate) IconButton(
          tooltip: '刷新随机密码',
          constraints: const BoxConstraints(minWidth: 30, minHeight: 30),
          padding: const EdgeInsets.all(6),
          visualDensity: VisualDensity.compact,
          onPressed: _passwordRefreshBusy ? null : _refreshAccessPassword,
          icon: _passwordRefreshBusy
            ? const SizedBox(width: 15, height: 15, child: CircularProgressIndicator(strokeWidth: 2))
            : Icon(Icons.refresh_rounded, size: 17, color: _mutedColor),
        ),
        _copyButton(value),
      ]),
    );
    final caption = Text(label, style: TextStyle(fontSize: 13, color: _mutedColor));
    return Padding(
      padding: const EdgeInsets.only(bottom: 5),
      child: compact
          ? Column(crossAxisAlignment: CrossAxisAlignment.start,
              children: [caption, const SizedBox(height: 3), field])
          : Row(children: [
              SizedBox(width: 82, child: caption),
              const SizedBox(width: 6),
              Expanded(child: field),
            ]),
    );
  }

  Widget _copyButton(String value) {
    return IconButton(
      tooltip: '复制',
      constraints: const BoxConstraints(minWidth: 30, minHeight: 30),
      padding: const EdgeInsets.all(6),
      visualDensity: VisualDensity.compact,
      onPressed: value.isEmpty ? null : () => _copy(value),
      icon: const Icon(Icons.copy_rounded, size: 16),
      color: _mutedColor,
    );
  }

  Widget _metric(String label, String value, double percent, {bool compact = false}) {
    final bar = LinearProgressIndicator(
      value: (percent / 100).clamp(0.0, 1.0).toDouble(),
      color: _accent,
      backgroundColor: _accent.withOpacity(0.12),
      minHeight: 6,
      borderRadius: BorderRadius.circular(5),
    );
    final caption = Text(label, style: TextStyle(fontSize: 13, color: _mutedColor));
    final amount = Text(value, style: const TextStyle(
      fontSize: 12, fontWeight: FontWeight.w500));
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: compact
          ? Column(children: [
              Row(children: [Expanded(child: caption), amount]),
              const SizedBox(height: 5), bar,
            ])
          : Row(children: [
              SizedBox(width: 58, child: caption),
              Expanded(child: bar),
              const SizedBox(width: 8),
              SizedBox(width: 120, child: Align(alignment: Alignment.centerRight, child: amount)),
            ]),
    );
  }

  List<String> _windowsDetails() {
    // The native formatter yields ProductName [DisplayVersion] [(Build n.ubr)].
    // Preserve the edition (including LTSC/year) and only split known suffixes.
    var name = _windowsVersion.trim();
    final build = RegExp(r'\s*\(Build\s+([^)]+)\)\s*$').firstMatch(name);
    final buildText = build?.group(1) ?? '';
    if (build != null) name = name.substring(0, build.start).trim();
    final release = RegExp(r'\s+(\d{2}H[12]|\d{4})$').firstMatch(name);
    // A four-digit Windows Server/LTSC product year is not a release suffix.
    final releaseText = release != null && release.group(1)!.contains('H')
        ? release.group(1)! : '';
    if (releaseText.isNotEmpty) name = name.substring(0, release!.start).trim();
    return [name, [releaseText, buildText].where((v) => v.isNotEmpty).join(' · ')];
  }

  Widget _dashboard(BuildContext context) {
    return SingleChildScrollView(
      padding: const EdgeInsets.all(12),
      child: LayoutBuilder(builder: (context, constraints) =>
          _dashboardContents(context, constraints.maxWidth)),
    );
  }

  Widget _dashboardContents(BuildContext context, double width) {
    final twoColumns = width >= 680;
    final innerWidth = (twoColumns ? (width - 12) / 2 : width) - 28;
    final compactAccess = innerWidth < 320;
    final compactMetrics = innerWidth < 285;
    final id = gFFI.serverModel.serverId.text;
    final accessPassword = gFFI.serverModel.actualTemporaryPassword;
    final endpoint = _ip.isEmpty ? '' : '$_ip:21118';
    final connectStatus = gFFI.serverModel.connectStatus;
    final memoryPercent = _percent(_memoryUsedBytes, _memoryTotalBytes);
    final diskUsed = _diskTotalBytes > 0 ? _diskTotalBytes - _diskAvailableBytes : 0;
    final diskPercent = _percent(diskUsed, _diskTotalBytes);
    final windows = _windowsDetails();

    final remoteCard = _card(context, '远程访问', Icons.security_rounded,
      Column(mainAxisSize: MainAxisSize.min, children: [
        _accessField('CatDesk ID', id, large: true, compact: compactAccess),
        _accessField('随机密码', accessPassword, large: true, rotate: true, compact: compactAccess),
        _accessField('IP 地址', endpoint, compact: compactAccess),
      ]));

    final deviceCard = _card(context, '设备信息', Icons.computer_rounded,
      Column(mainAxisSize: MainAxisSize.min, children: [
        _row('计算机名', _computerName, emphasize: true),
        _row('用户名', _userName),
        _row('操作系统', windows[0]),
        if (windows[1].isNotEmpty) _row('系统版本', windows[1]),
      ]));

    final systemCard = _card(context, '系统状态', Icons.monitor_heart_outlined,
      Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
        if (_cpuBrand.isNotEmpty) Padding(
          padding: const EdgeInsets.only(bottom: 8),
          child: Text(_cpuBrand, maxLines: 2, overflow: TextOverflow.ellipsis,
            style: TextStyle(fontSize: 12, color: _mutedColor)),
        ),
        _metric('CPU', '${_cpuUsage.toStringAsFixed(0)}%', _cpuUsage, compact: compactMetrics),
        _metric('内存', '${_formatMemory(_memoryUsedBytes)} / ${_formatMemory(_memoryTotalBytes)}', memoryPercent, compact: compactMetrics),
        _metric('系统盘', _diskTotalBytes <= 0 ? '—' :
          '${_formatBytes(diskUsed)} / ${_formatBytes(_diskTotalBytes)}', diskPercent, compact: compactMetrics),
        _row('运行时间', _formatUptime(_uptimeSeconds)),
      ]));

    final runtimeCard = _card(context, '运行状态', Icons.health_and_safety_outlined,
      Column(mainAxisSize: MainAxisSize.min, children: [
        _row('CatDesk 服务', '', status: _stateLabel(
          _serviceRunning == null ? '正在获取' :
          _serviceRunning! ? '正常运行' : '未运行', _serviceRunning)),
        _row('服务器连接', '', status: _stateLabel(
          connectStatus == 1 ? '已连接' : connectStatus == 0 ? '连接中' : '连接异常',
          connectStatus == 1 ? true : connectStatus == 0 ? null : false)),
        _row('局域网发现', '', status: _stateLabel(
          _lanDiscoveryEnabled == null ? '正在获取' :
          _lanDiscoveryEnabled! ? '已启用' : '已停用', _lanDiscoveryEnabled)),
        Divider(color: _lineColor, height: 10),
        _row('Stable 版本', _updates.latestVersion),
        _row('更新状态', '', status: Text(_updates.statusText,
          style: TextStyle(fontSize: 13, height: 1.35,
            color: _updates.hasError ? Theme.of(context).colorScheme.error : null,
            fontWeight: FontWeight.w500))),
        _row('上次检查', _updates.lastCheck),

      ]));

    Widget equalRow(Widget left, Widget right) => IntrinsicHeight(
      child: Row(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Expanded(child: left),
        const SizedBox(width: 12),
        Expanded(child: right),
      ]));

    if (twoColumns) {
      return Column(children: [
        equalRow(remoteCard, deviceCard),
        const SizedBox(height: 12),
        equalRow(systemCard, runtimeCard),
      ]);
    }
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      remoteCard, const SizedBox(height: 12),
      deviceCard, const SizedBox(height: 12),
      systemCard, const SizedBox(height: 12), runtimeCard,
    ]);
  }

  Widget _managementShell() {
    const names = ['概览', '远程连接', '文件传输', '远程终端', '局域网', '诊断'];
    const icons = [Icons.dashboard_outlined, Icons.desktop_windows_outlined,
      Icons.folder_outlined, Icons.terminal_rounded, Icons.lan_outlined,
      Icons.monitor_heart_outlined];
    return LayoutBuilder(builder: (context, constraints) {
      final compact = constraints.maxWidth < 620;
      return Row(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Container(
          width: compact ? 52 : 132,
          decoration: BoxDecoration(color: _cardColor,
            border: Border(right: BorderSide(color: _lineColor))),
          child: Column(children: [
            Expanded(child: ListView(
              padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 10),
              children: List.generate(names.length, (index) {
                final selected = _tabIndex == index;
                final color = selected ? _accent : _mutedColor;
                return Padding(
                  padding: const EdgeInsets.only(bottom: 4),
                  child: Material(
                    color: selected ? _accent.withOpacity(0.10) : Colors.transparent,
                    borderRadius: BorderRadius.circular(8),
                    child: Tooltip(message: names[index], child: InkWell(
                      borderRadius: BorderRadius.circular(8),
                      onTap: () {
                        _recordAdminActivity();
                        setState(() => _tabIndex = index);
                      },
                      child: SizedBox(height: 38, child: Row(
                        mainAxisAlignment: compact ? MainAxisAlignment.center : MainAxisAlignment.start,
                        children: [
                          if (!compact) const SizedBox(width: 10),
                          Icon(icons[index], size: 19, color: color),
                          if (!compact) ...[
                            const SizedBox(width: 8),
                            Expanded(child: Text(names[index], style: TextStyle(
                              fontSize: 13, color: color,
                              fontWeight: selected ? FontWeight.w600 : FontWeight.w400))),
                          ],
                        ],
                      )),
                    )),
                  ),
                );
              }),
            )),
            if (!compact) Padding(
              padding: const EdgeInsets.all(10),
              child: Text('10 分钟自动锁定', textAlign: TextAlign.center,
                style: TextStyle(fontSize: 11, color: _mutedColor)),
            ),
          ]),
        ),
        Expanded(child: ManagedUiScope(
          child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
            Padding(padding: const EdgeInsets.fromLTRB(16, 12, 16, 0),
              child: Text(names[_tabIndex], style: const TextStyle(
                fontSize: 18, fontWeight: FontWeight.w600))),
            Expanded(child: _managedAdminContent()),
          ]),
        )),
      ]);
    });
  }

  @override
  Widget build(BuildContext context) {
    final connectStatus = gFFI.serverModel.connectStatus;
    return Focus(
      autofocus: true,
      onKeyEvent: (_, __) {
        _recordAdminActivity();
        return KeyEventResult.ignored;
      },
      child: Listener(
        behavior: HitTestBehavior.translucent,
        onPointerDown: (_) => _recordAdminActivity(),
        onPointerMove: (_) => _recordAdminActivity(),
        onPointerSignal: (_) => _recordAdminActivity(),
        child: Container(
          color: _pageColor,
          child: Column(
        children: [
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 7),
            decoration: BoxDecoration(
              color: _cardColor,
              border: Border(bottom: BorderSide(color: _lineColor)),
            ),
            child: Row(
              children: [
                Container(
                  width: 32, height: 32,
                  decoration: BoxDecoration(color: MyTheme.accent, borderRadius: BorderRadius.circular(10)),
                  child: const Icon(Icons.desktop_windows_rounded, color: Colors.white, size: 21),
                ),
                const SizedBox(width: 12),
                const Text('CatDesk', style: TextStyle(fontSize: 22, fontWeight: FontWeight.w700)),
                const Spacer(),
                if (_adminUnlocked) ...[
                  Text('管理模式', style: TextStyle(fontSize: 12, color: _mutedColor)),
                  const SizedBox(width: 10),
                ],
                if (_adminUnlocked)
                  TextButton.icon(
                    onPressed: _lock,
                    icon: const Icon(Icons.lock_open_rounded, size: 19),
                    label: const Text('锁定'),
                  )
                else if (_managedEntries.visible)
                  OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      foregroundColor: _accent,
                      side: BorderSide(color: _accent.withOpacity(0.35)),
                      minimumSize: const Size(0, 34),
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)),
                    ),
                    onPressed: () => _unlock(),
                    icon: const Icon(Icons.lock_rounded, size: 18),
                    label: const Text('管理模式'),
                  ),
              ],
            ),
          ),
          Expanded(
            child: _adminUnlocked
                ? _managementShell()
                : _dashboard(context),
          ),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 3),
            decoration: BoxDecoration(
              color: _cardColor,
              border: Border(top: BorderSide(color: _lineColor)),
            ),
            child: Row(children: [
              _stateLabel(connectStatus == 1 ? '已连接服务器' : connectStatus == 0 ? '连接中' : '网络异常',
                connectStatus == 1 ? true : connectStatus == 0 ? null : false),
              const Spacer(),
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: _managedEntries.versionTapped,
                child: Text('v$_version / Build $_build',
                    style: Theme.of(context).textTheme.bodySmall),
              ),
              const SizedBox(width: 8),
              SizedBox(height: 18, child: VerticalDivider(width: 1, color: _lineColor)),
              const SizedBox(width: 8),
              TextButton(
                style: TextButton.styleFrom(
                  foregroundColor: _accent,
                  minimumSize: const Size(0, 24),
                  padding: const EdgeInsets.symmetric(horizontal: 4),
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  textStyle: const TextStyle(fontSize: 12, fontWeight: FontWeight.w500),
                ),
                onPressed: _updates.checking ? null : _updates.check,
                child: Text(_updates.checking ? '正在检查…' : '检查更新'),
              ),
            ]),
          ),
        ],
          ),
        ),
      ),
    );
  }
}
