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
import 'package:window_manager/window_manager.dart';

class ManagedDashboardPage extends StatefulWidget {
  const ManagedDashboardPage({Key? key}) : super(key: key);

  @override
  State<ManagedDashboardPage> createState() => _ManagedDashboardPageState();
}

class _ManagedDashboardPageState extends State<ManagedDashboardPage>
    with WidgetsBindingObserver {
  Timer? _systemTimer;
  Timer? _ipTimer;
  Timer? _adminLockTimer;
  Timer? _securityTimer;

  static const Duration _adminIdleTimeout = Duration(minutes: 10);
  final TextEditingController _managedTargetController = TextEditingController();
  bool _managedLaunchBusy = false;

  bool _adminUnlocked = false;
  int _tabIndex = 0;
  bool _passwordRefreshBusy = false;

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
  DateTime _lastDiskRefresh = DateTime.fromMillisecondsSinceEpoch(0);

  @override
  void initState() {
    super.initState();
    windowManager.setTitle('CatDesk');
    WidgetsBinding.instance.addObserver(this);
    gFFI.serverModel.addListener(_onServerModelChanged);
    _loadStaticInfo();
    _refreshIp();
    _refreshSystemInfo();
    _systemTimer =
        Timer.periodic(const Duration(seconds: 10), (_) => _refreshSystemInfo());
    _ipTimer = Timer.periodic(const Duration(seconds: 10), (_) => _refreshIp());
    _securityTimer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (_adminUnlocked && bind.mainIsWindowsSessionLocked()) {
        _lock();
      }
    });
  }

  void _onServerModelChanged() {
    if (mounted) {
      setState(() {});
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    gFFI.serverModel.removeListener(_onServerModelChanged);
    _systemTimer?.cancel();
    _ipTimer?.cancel();
    _adminLockTimer?.cancel();
    _securityTimer?.cancel();
    _managedTargetController.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    super.didChangeAppLifecycleState(state);
    if (state == AppLifecycleState.resumed) {
      _refreshIp();
      _refreshSystemInfo();
    }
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
    if (!mounted || !await _shouldRefresh()) return;
    try {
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
    }
  }

  Future<void> _refreshSystemInfo() async {
    if (!mounted || !await _shouldRefresh()) return;
    try {
      final refreshDisk =
          DateTime.now().difference(_lastDiskRefresh) >= const Duration(seconds: 60);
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
        final diskTotal = (decoded['disk_total'] as num?)?.toInt() ?? 0;
        final diskAvailable = (decoded['disk_available'] as num?)?.toInt() ?? 0;
        if (diskTotal > 0) {
          _diskTotalBytes = diskTotal;
          _diskAvailableBytes = diskAvailable;
          _lastDiskRefresh = DateTime.now();
        }
      });
    } catch (e) {
      debugPrint('Failed to refresh Cat dashboard system info: ' + e.toString());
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
      if (mounted) showToast('密码尚未刷新，请稍后重试');
    } catch (_) {
      if (mounted) showToast('密码刷新失败，请稍后重试');
    } finally {
      if (mounted) setState(() => _passwordRefreshBusy = false);
    }
  }

  Future<void> _unlock({int initialTab = 1}) async {
    final controller = TextEditingController();
    var errorText = '';
    var busy = false;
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
              if (mounted) {
                setState(() {
                  _adminUnlocked = true;
                  _tabIndex = initialTab;
                });
                _recordAdminActivity();
              }
              if (dialogContext.mounted) Navigator.of(dialogContext).pop();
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
                    hintText: '输入密码以显示连接功能',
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
    controller.dispose();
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
  }

  Future<void> _launchManagedTool({
    required bool fileTransfer,
    required bool terminal,
  }) async {
    final id = _managedTargetController.text.trim();
    if (id.isEmpty || _managedLaunchBusy) return;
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
    required String title,
    required String description,
    required String buttonText,
    required bool fileTransfer,
    required bool terminal,
  }) {
    return Center(
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(24),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 620),
          child: Card(
            elevation: 0,
            shape: RoundedRectangleBorder(
              side: BorderSide(
                  color: Theme.of(context).dividerColor.withOpacity(0.35)),
              borderRadius: BorderRadius.circular(12),
            ),
            child: Padding(
              padding: const EdgeInsets.all(24),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Icon(icon, color: MyTheme.accent, size: 24),
                      const SizedBox(width: 10),
                      Text(
                        title,
                        style: const TextStyle(
                          fontSize: 18,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 10),
                  Text(
                    description,
                    style: TextStyle(
                      color: Theme.of(context)
                          .textTheme
                          .bodyMedium
                          ?.color
                          ?.withOpacity(0.72),
                    ),
                  ),
                  const SizedBox(height: 20),
                  TextField(
                    controller: _managedTargetController,
                    enabled: !_managedLaunchBusy,
                    autofocus: true,
                    keyboardType: TextInputType.visiblePassword,
                    decoration: const InputDecoration(
                      labelText: '远程 RustDesk ID',
                      hintText: '输入目标设备 ID',
                      border: OutlineInputBorder(),
                    ),
                    onChanged: (_) {
                      _recordAdminActivity();
                      setState(() {});
                    },
                    onSubmitted: (_) {
                      _launchManagedTool(
                        fileTransfer: fileTransfer,
                        terminal: terminal,
                      );
                    },
                  ),
                  const SizedBox(height: 16),
                  Align(
                    alignment: Alignment.centerRight,
                    child: FilledButton.icon(
                      onPressed: _managedLaunchBusy ||
                              _managedTargetController.text.trim().isEmpty
                          ? null
                          : () => _launchManagedTool(
                                fileTransfer: fileTransfer,
                                terminal: terminal,
                              ),
                      icon: _managedLaunchBusy
                          ? const SizedBox(
                              width: 16,
                              height: 16,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            )
                          : Icon(icon, size: 18),
                      label: Text(buttonText),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _managedAdminContent() {
    switch (_tabIndex) {
      case 1:
        return const Padding(
          padding: EdgeInsets.only(top: 8),
          child: ConnectionPage(),
        );
      case 2:
        return _managedToolLauncher(
          icon: Icons.folder_copy_outlined,
          title: '文件传输',
          description: '复用 RustDesk 原生文件传输窗口连接目标设备。',
          buttonText: '打开文件传输',
          fileTransfer: true,
          terminal: false,
        );
      case 3:
        return _managedToolLauncher(
          icon: Icons.terminal_rounded,
          title: '远程终端',
          description: '复用 RustDesk 原生 Terminal 功能连接目标设备。',
          buttonText: '打开终端',
          fileTransfer: false,
          terminal: true,
        );
      case 4:
        return const ManagedLanPage();
      case 5:
        return const ManagedDiagnosticsPage();
      default:
        return _dashboard(context);
    }
  }

  Widget _statusDot(bool ok, String okText, String badText) {
    final color = ok ? const Color(0xFF2E9B65) : const Color(0xFFD9534F);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(Icons.circle, size: 10, color: color),
        const SizedBox(width: 7),
        Text(ok ? okText : badText),
      ],
    );
  }

  Widget _card(BuildContext context, String title, IconData icon, Widget child) {
    return ConstrainedBox(
      constraints: const BoxConstraints(minHeight: 224),
      child: Card(
        elevation: 0,
        margin: EdgeInsets.zero,
        shape: RoundedRectangleBorder(
          side:
              BorderSide(color: Theme.of(context).dividerColor.withOpacity(0.35)),
          borderRadius: BorderRadius.circular(12),
        ),
        child: Padding(
          padding: const EdgeInsets.all(18),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Container(
                    width: 42,
                    height: 42,
                    decoration: BoxDecoration(
                      color: MyTheme.accent.withOpacity(0.11),
                      borderRadius: BorderRadius.circular(10),
                    ),
                    child: Icon(icon, size: 24, color: MyTheme.accent),
                  ),
                  const SizedBox(width: 12),
                  Text(
                    title,
                    style: const TextStyle(
                      fontSize: 19,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 16),
              child,
            ],
          ),
        ),
      ),
    );
  }

  Widget _row(String label, String value,
      {Widget? trailing, bool emphasize = false}) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 5),
      child: Row(
        children: [
          SizedBox(
            width: 112,
            child: Text(
              label,
              style: TextStyle(
                color: Theme.of(context)
                    .textTheme
                    .bodyMedium
                    ?.color
                    ?.withOpacity(0.62),
              ),
            ),
          ),
          Expanded(
            child: SelectableText(
              value.isEmpty ? '--' : value,
              maxLines: 2,
              style: TextStyle(
                fontSize: emphasize ? 17 : 14,
                fontWeight: emphasize ? FontWeight.w600 : FontWeight.w400,
              ),
            ),
          ),
          if (trailing != null) trailing,
        ],
      ),
    );
  }

  Widget _accessField(String label, String value,
      {bool large = false, bool rotate = false}) {
    final color = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.only(bottom: 10),
      child: Row(
        children: [
          SizedBox(width: 92, child: Text(label)),
          Expanded(
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 2),
              decoration: BoxDecoration(
                color: color.primary.withOpacity(0.08),
                borderRadius: BorderRadius.circular(9),
              ),
              child: Row(children: [
                Expanded(child: SelectableText(value.isEmpty ? '--' : value,
                  maxLines: 1,
                  style: TextStyle(fontSize: large ? 20 : 16,
                    fontWeight: large ? FontWeight.w700 : FontWeight.w500))),
                if (rotate) IconButton(
                  tooltip: '刷新访问密码',
                  constraints: const BoxConstraints(minWidth: 36, minHeight: 36),
                  padding: const EdgeInsets.all(6),
                  onPressed: _passwordRefreshBusy ? null : _refreshAccessPassword,
                  icon: _passwordRefreshBusy
                    ? const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2))
                    : const Icon(Icons.refresh_rounded, size: 20),
                ),
                _copyButton(value),
              ]),
            ),
          ),
        ],
      ),
    );
  }

  Widget _copyButton(String value) {
    return IconButton(
      tooltip: '复制',
      visualDensity: VisualDensity.compact,
      onPressed: value.isEmpty ? null : () => _copy(value),
      icon: const Icon(Icons.copy_rounded, size: 18),
    );
  }

  Widget _metric(String label, String value, double percent) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 13),
      child: Column(
        children: [
          Row(
            children: [
              Expanded(child: Text(label)),
              Text(value, style: const TextStyle(fontWeight: FontWeight.w600)),
            ],
          ),
          const SizedBox(height: 6),
          LinearProgressIndicator(
            value: (percent / 100).clamp(0, 1),
            minHeight: 6,
            borderRadius: BorderRadius.circular(5),
          ),
        ],
      ),
    );
  }

  Widget _dashboard(BuildContext context) {
    final id = gFFI.serverModel.serverId.text;
    final accessPassword = gFFI.serverModel.actualTemporaryPassword;
    final endpoint = _ip.isEmpty ? '' : '$_ip:21118';
    final connectStatus = gFFI.serverModel.connectStatus;
    final memoryPercent = _percent(_memoryUsedBytes, _memoryTotalBytes);
    final diskUsed =
        _diskTotalBytes > 0 ? _diskTotalBytes - _diskAvailableBytes : 0;
    final diskPercent = _percent(diskUsed, _diskTotalBytes);

    final deviceCard = _card(
      context,
      '设备信息',
      Icons.computer_rounded,
      Column(
        children: [
          _row('计算机名', _computerName, emphasize: true),
          _row('用户名', _userName),
          _row('Windows', _windowsVersion),
          _row('CatDesk 版本', _version),
          _row('Build', _build),
        ],
      ),
    );

    final remoteCard = _card(
      context,
      '远程访问',
      Icons.security_rounded,
      Column(
        children: [
          _accessField('CatDesk ID', id, large: true),
          _accessField('访问密码', accessPassword, large: true, rotate: true),
          _accessField('IP 地址', endpoint),
        ],
      ),
    );

    final systemCard = _card(
      context,
      '系统状态',
      Icons.monitor_heart_outlined,
      Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (_cpuBrand.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(bottom: 12),
              child: Text(
                _cpuBrand,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: Theme.of(context)
                      .textTheme
                      .bodySmall
                      ?.color
                      ?.withOpacity(0.7),
                ),
              ),
            ),
          _metric('CPU', _cpuUsage.toStringAsFixed(0) + '%', _cpuUsage),
          _metric(
            '内存',
            _formatMemory(_memoryUsedBytes) +
                ' / ' +
                _formatMemory(_memoryTotalBytes),
            memoryPercent,
          ),
          _metric(
            '系统盘',
            _diskTotalBytes <= 0
                ? '--'
                : _formatBytes(diskUsed) +
                    ' / ' +
                    _formatBytes(_diskTotalBytes),
            diskPercent,
          ),
          _row('运行时间', _formatUptime(_uptimeSeconds)),
        ],
      ),
    );

    final runtimeCard = _card(
      context,
      '运行状态',
      Icons.health_and_safety_outlined,
      Column(
        children: [
          _row(
            'CatDesk 服务',
            '',
            trailing: _statusDot(
              bind.mainGetOptionSync(key: 'stop-service') != 'Y',
              '正常运行',
              '服务停止',
            ),
          ),
          _row(
            '服务器连接',
            '',
            trailing: _statusDot(
              connectStatus == 1,
              '已连接',
              connectStatus == 0 ? '连接中' : '连接异常',
            ),
          ),
          _row(
            '更新通道',
            'Stable' + (_version.isEmpty ? '' : ' / ' + _version),
          ),
          const SizedBox(height: 10),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              OutlinedButton.icon(
                onPressed: id.isEmpty ? null : () => _copy(id),
                icon: const Icon(Icons.badge_outlined, size: 18),
                label: const Text('复制 ID'),
              ),
              OutlinedButton.icon(
                onPressed: endpoint.isEmpty ? null : () => _copy(endpoint),
                icon: const Icon(Icons.lan_outlined, size: 18),
                label: const Text('复制 IP'),
              ),
              OutlinedButton.icon(
                onPressed: () {
                  if (_adminUnlocked) {
                    _recordAdminActivity();
                    setState(() => _tabIndex = 5);
                  } else {
                    _unlock(initialTab: 5);
                  }
                },
                icon: const Icon(Icons.system_update_alt_rounded, size: 17),
                label: const Text('检查更新'),
              ),
              IconButton(
                tooltip: '刷新状态',
                onPressed: () {
                  _refreshIp();
                  _refreshSystemInfo();
                },
                icon: const Icon(Icons.refresh_rounded),
              ),
            ],
          ),
        ],
      ),
    );

    Widget equalRow(Widget left, Widget right) {
      return IntrinsicHeight(
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Expanded(child: left),
            const SizedBox(width: 16),
            Expanded(child: right),
          ],
        ),
      );
    }

    return SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: LayoutBuilder(
        builder: (context, constraints) {
          if (constraints.maxWidth >= 740) {
            return Column(
              children: [
                equalRow(remoteCard, deviceCard),
                const SizedBox(height: 16),
                equalRow(systemCard, runtimeCard),
              ],
            );
          }
          return Column(
            children: [
              remoteCard,
              const SizedBox(height: 16),
              deviceCard,
              const SizedBox(height: 16),
              systemCard,
              const SizedBox(height: 16),
              runtimeCard,
            ],
          );
        },
      ),
    );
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
          color: Theme.of(context).scaffoldBackgroundColor,
          child: Column(
        children: [
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 14),
            decoration: BoxDecoration(
              color: Theme.of(context).colorScheme.background,
              border: Border(
                bottom: BorderSide(
                  color: Theme.of(context).dividerColor.withOpacity(0.35),
                ),
              ),
            ),
            child: Row(
              children: [
                Container(
                  width: 42, height: 42,
                  decoration: BoxDecoration(color: MyTheme.accent, borderRadius: BorderRadius.circular(10)),
                  child: const Icon(Icons.desktop_windows_rounded, color: Colors.white, size: 25),
                ),
                const SizedBox(width: 12),
                const Text('CatDesk', style: TextStyle(fontSize: 26, fontWeight: FontWeight.w700)),
                const Spacer(),
                if (_adminUnlocked)
                  PopupMenuButton<int>(
                    tooltip: '管理功能',
                    icon: const Icon(Icons.menu_rounded),
                    initialValue: _tabIndex,
                    onSelected: (value) {
                      _recordAdminActivity();
                      setState(() => _tabIndex = value);
                    },
                    itemBuilder: (_) => const [
                      PopupMenuItem(value: 0, child: Text('概览')),
                      PopupMenuItem(value: 1, child: Text('连接')),
                      PopupMenuItem(value: 2, child: Text('文件传输')),
                      PopupMenuItem(value: 3, child: Text('远程终端')),
                      PopupMenuItem(value: 4, child: Text('局域网')),
                      PopupMenuItem(value: 5, child: Text('诊断')),
                    ],
                  ),
                if (_adminUnlocked)
                  TextButton.icon(
                    onPressed: _lock,
                    icon: const Icon(Icons.lock_open_rounded, size: 19),
                    label: const Text('管理模式 · 10分钟自动锁定'),
                  )
                else
                  OutlinedButton.icon(
                    onPressed: () => _unlock(),
                    icon: const Icon(Icons.lock_rounded, size: 18),
                    label: const Text('管理模式'),
                  ),
              ],
            ),
          ),
          Expanded(
            child: _adminUnlocked
                ? _managedAdminContent()
                : _dashboard(context),
          ),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 10),
            decoration: BoxDecoration(
              color: Theme.of(context).colorScheme.background,
              border: Border(top: BorderSide(color: Theme.of(context).dividerColor.withOpacity(0.35))),
            ),
            child: Row(children: [
              _statusDot(connectStatus == 1, '已连接服务器', connectStatus == 0 ? '连接中' : '网络异常'),
              const Spacer(),
              Text('v$_version / Build $_build', style: Theme.of(context).textTheme.bodySmall),
            ]),
          ),
        ],
          ),
        ),
      ),
    );
  }
}
