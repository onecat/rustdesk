import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'managed_update_controller.dart';
import 'managed_ui_style.dart';

class ManagedDiagnosticsPage extends StatefulWidget {
  const ManagedDiagnosticsPage({Key? key, this.updateController}) : super(key: key);

  final ManagedUpdateController? updateController;

  @override
  State<ManagedDiagnosticsPage> createState() => _ManagedDiagnosticsPageState();
}

class _ProbeResult {
  final String name;
  final String host;
  final int port;
  final bool ok;
  final String address;
  final int elapsedMs;
  final String error;

  const _ProbeResult({
    required this.name,
    required this.host,
    required this.port,
    required this.ok,
    required this.address,
    required this.elapsedMs,
    required this.error,
  });
}

class _ManagedDiagnosticsPageState extends State<ManagedDiagnosticsPage> {
  bool _loadingNetwork = false;
  bool _runningDiagnostics = false;
  late final ManagedUpdateController _updates;
  Process? _networkProcess;
  bool get _checkingUpdate => _updates.checking;

  List<Map<String, dynamic>> _interfaces = const [];
  List<_ProbeResult> _probes = const [];
  Map<String, dynamic> _serverConfig = const {};
  Map<String, dynamic> get _updateState => _updates.state;
  String _networkError = '';
  DateTime? _diagnosticTime;

  @override
  void initState() {
    super.initState();
    _updates = widget.updateController ?? ManagedUpdateController();
    _updates.addListener(_onUpdateState);
    _refreshAll();
  }

  void _onUpdateState() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    _networkProcess?.kill();
    _updates.removeListener(_onUpdateState);
    if (widget.updateController == null) _updates.dispose();
    super.dispose();
  }

  Future<void> _refreshAll() async {
    await Future.wait([
      _loadServerConfig(),
      _loadNetworkInfo(),
      _updates.load(),
    ]);
    await _runDiagnostics();
  }

  Future<void> _loadServerConfig() async {
    try {
      final raw = await bind.mainGetCommon(key: 'managed-server-config');
      final decoded = jsonDecode(raw);
      if (decoded is Map<String, dynamic> && mounted) {
        setState(() => _serverConfig = decoded);
      }
    } catch (e) {
      debugPrint('Failed to load R11 server config: $e');
    }
  }

  String _networkType(String alias, String description) {
    final text = '$alias $description'.toLowerCase();
    if (text.contains('virtual') ||
        text.contains('vmware') ||
        text.contains('vbox') ||
        text.contains('hyper-v') ||
        text.contains('vethernet') ||
        text.contains('docker') ||
        text.contains('wsl') ||
        text.contains('tailscale') ||
        text.contains('zerotier')) {
      return 'Virtual';
    }
    if (text.contains('wi-fi') ||
        text.contains('wifi') ||
        text.contains('wireless') ||
        text.contains('wlan')) {
      return 'Wi-Fi';
    }
    if (text.contains('ethernet')) return 'Ethernet';
    return 'Other';
  }

  Future<void> _loadNetworkInfo() async {
    if (_loadingNetwork) return;
    setState(() {
      _loadingNetwork = true;
      _networkError = '';
    });

    const script = r'''
$items = Get-NetIPConfiguration | ForEach-Object {
  $adapter = $_.NetAdapter
  [PSCustomObject]@{
    alias = [string]$_.InterfaceAlias
    description = [string]$_.InterfaceDescription
    status = if ($adapter) { [string]$adapter.Status } else { "" }
    mac = if ($adapter) { [string]$adapter.MacAddress } else { "" }
    ipv4 = [string](@($_.IPv4Address | ForEach-Object { $_.IPAddress }) -join ", ")
    gateway = [string](@($_.IPv4DefaultGateway | ForEach-Object { $_.NextHop }) -join ", ")
    dns = [string](@($_.DNSServer.ServerAddresses) -join ", ")
  }
}
$items | ConvertTo-Json -Compress
''';

    try {
      final process = await Process.start(
        'powershell.exe',
        const [
          '-NoProfile',
          '-NonInteractive',
          '-ExecutionPolicy',
          'Bypass',
          '-Command',
          script,
        ],
      );
      _networkProcess = process;
      if (!mounted) process.kill();
      // Drain both pipes concurrently, even if the page closed during startup.
      final result = await Future.wait<Object>([
        process.exitCode,
        process.stdout.transform(systemEncoding.decoder).join(),
        process.stderr.transform(systemEncoding.decoder).join(),
        process.stdin.close().then<Object>((_) => true),
      ]).timeout(const Duration(seconds: 8), onTimeout: () {
        process.kill();
        throw TimeoutException('读取网络信息超时');
      });
      if (!mounted) return;
      if (result[0] != 0) {
        throw Exception(result[2].toString().trim());
      }

      final text = result[1].toString().trim();
      final decoded = text.isEmpty ? <dynamic>[] : jsonDecode(text);
      final items = decoded is List ? decoded : [decoded];
      final interfaces = <Map<String, dynamic>>[];
      for (final item in items) {
        if (item is! Map) continue;
        final map = Map<String, dynamic>.from(item);
        final alias = map['alias']?.toString() ?? '';
        final description = map['description']?.toString() ?? '';
        map['type'] = _networkType(alias, description);
        interfaces.add(map);
      }
      interfaces.sort((a, b) {
        final aUp = (a['status']?.toString().toLowerCase() == 'up') ? 0 : 1;
        final bUp = (b['status']?.toString().toLowerCase() == 'up') ? 0 : 1;
        if (aUp != bUp) return aUp.compareTo(bUp);
        return (a['alias']?.toString() ?? '')
            .compareTo(b['alias']?.toString() ?? '');
      });

      if (mounted) setState(() => _interfaces = interfaces);
    } catch (e) {
      if (mounted) {
        setState(() => _networkError = e.toString());
      }
    } finally {
      _networkProcess = null;
      if (mounted) setState(() => _loadingNetwork = false);
    }
  }

  Future<_ProbeResult> _tcpProbe(
    String name,
    String host,
    int port,
  ) async {
    final watch = Stopwatch()..start();
    String address = '';
    try {
      final addresses =
          await InternetAddress.lookup(host).timeout(const Duration(seconds: 3));
      if (addresses.isEmpty) throw const SocketException('DNS 无结果');
      final preferred = addresses.firstWhere(
        (a) => a.type == InternetAddressType.IPv4,
        orElse: () => addresses.first,
      );
      address = preferred.address;

      final socket = await Socket.connect(
        preferred,
        port,
        timeout: const Duration(seconds: 3),
      );
      socket.destroy();
      watch.stop();
      return _ProbeResult(
        name: name,
        host: host,
        port: port,
        ok: true,
        address: address,
        elapsedMs: watch.elapsedMilliseconds,
        error: '',
      );
    } catch (e) {
      watch.stop();
      return _ProbeResult(
        name: name,
        host: host,
        port: port,
        ok: false,
        address: address,
        elapsedMs: watch.elapsedMilliseconds,
        error: e.toString(),
      );
    }
  }

  Future<_ProbeResult> _localDirectProbe(int port) async {
    final watch = Stopwatch()..start();
    try {
      final socket = await Socket.connect(
        InternetAddress.loopbackIPv4,
        port,
        timeout: const Duration(seconds: 2),
      );
      socket.destroy();
      watch.stop();
      return _ProbeResult(
        name: 'Direct',
        host: '127.0.0.1',
        port: port,
        ok: true,
        address: '127.0.0.1',
        elapsedMs: watch.elapsedMilliseconds,
        error: '',
      );
    } catch (e) {
      watch.stop();
      return _ProbeResult(
        name: 'Direct',
        host: '127.0.0.1',
        port: port,
        ok: false,
        address: '127.0.0.1',
        elapsedMs: watch.elapsedMilliseconds,
        error: e.toString(),
      );
    }
  }

  int _intConfig(String key, int fallback) =>
      (_serverConfig[key] as num?)?.toInt() ?? fallback;

  String _stringConfig(String key, String fallback) =>
      _serverConfig[key]?.toString() ?? fallback;

  Future<void> _runDiagnostics() async {
    if (!mounted || _runningDiagnostics) return;
    if (_serverConfig.isEmpty) await _loadServerConfig();
    if (!mounted || _runningDiagnostics) return;

    setState(() => _runningDiagnostics = true);
    final rendezvous =
        _stringConfig('rendezvous', 'rustdesk-server.catmak.name');
    final relay = _stringConfig('relay', 'rustdesk-relay.catmak.name');
    final api = _stringConfig('api', 'rustdesk-api.catmak.name');

    final results = await Future.wait([
      _tcpProbe('ID Server', rendezvous, _intConfig('rendezvous_port', 21116)),
      _tcpProbe('Relay', relay, _intConfig('relay_port', 21117)),
      _tcpProbe('API', api, _intConfig('api_port', 443)),
      _localDirectProbe(_intConfig('direct_port', 21118)),
    ]);

    if (mounted) {
      setState(() {
        _probes = results;
        _diagnosticTime = DateTime.now();
        _runningDiagnostics = false;
      });
    }
  }

  String _formatUnix(dynamic value) {
    final unix = (value as num?)?.toInt() ?? 0;
    if (unix <= 0) return '--';
    final t = DateTime.fromMillisecondsSinceEpoch(unix * 1000).toLocal();
    return '${t.year}-${t.month.toString().padLeft(2, '0')}-${t.day.toString().padLeft(2, '0')} '
        '${t.hour.toString().padLeft(2, '0')}:${t.minute.toString().padLeft(2, '0')}:${t.second.toString().padLeft(2, '0')}';
  }

  Widget _section(String title, IconData icon, Widget child) {
    return Card(
      color: managedSurface(context),
      surfaceTintColor: Colors.transparent,
      elevation: 0,
      margin: const EdgeInsets.only(bottom: 12),
      shape: RoundedRectangleBorder(
        side: BorderSide(
          color: managedBorder(context),
        ),
        borderRadius: BorderRadius.circular(12),
      ),
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(icon, size: 20, color: MyTheme.accent),
                const SizedBox(width: 8),
                Text(
                  title,
                  style: const TextStyle(
                    fontSize: 16,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ],
            ),
            const SizedBox(height: 10),
            child,
          ],
        ),
      ),
    );
  }

  Widget _kv(String label, String value, {Widget? trailing}) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 5),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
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
                    ?.withOpacity(0.58),
              ),
            ),
          ),
          Expanded(child: SelectableText(value.isEmpty ? '--' : value)),
          if (trailing != null) trailing,
        ],
      ),
    );
  }

  Widget _networkSection() {
    if (_loadingNetwork && _interfaces.isEmpty) {
      return const Center(child: CircularProgressIndicator());
    }
    if (_networkError.isNotEmpty && _interfaces.isEmpty) {
      return Text('读取网络配置失败：$_networkError');
    }

    return Column(
      children: _interfaces.map((item) {
        final status = item['status']?.toString() ?? '';
        final up = status.toLowerCase() == 'up';
        return Container(
          padding: const EdgeInsets.symmetric(vertical: 10),
          decoration: BoxDecoration(
            border: Border(
              bottom: BorderSide(
                color: Theme.of(context).dividerColor.withOpacity(0.22),
              ),
            ),
          ),
          child: Column(
            children: [
              Row(
                children: [
                  Icon(
                    up ? Icons.lan_rounded : Icons.link_off_rounded,
                    size: 18,
                    color: up
                        ? const Color(0xFF2E9B65)
                        : Theme.of(context).disabledColor,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      item['alias']?.toString() ?? '--',
                      style: const TextStyle(fontWeight: FontWeight.w600),
                    ),
                  ),
                  Text(item['type']?.toString() ?? 'Other'),
                  const SizedBox(width: 12),
                  Text(up ? 'Up' : (status.isEmpty ? '--' : status)),
                ],
              ),
              const SizedBox(height: 5),
              _kv('IPv4', item['ipv4']?.toString() ?? ''),
              _kv('MAC', item['mac']?.toString() ?? ''),
              _kv('网关', item['gateway']?.toString() ?? ''),
              _kv('DNS', item['dns']?.toString() ?? ''),
              _kv('适配器', item['description']?.toString() ?? ''),
            ],
          ),
        );
      }).toList(),
    );
  }

  String _diagnosticSummary() {
    if (_probes.isEmpty) return _runningDiagnostics ? '诊断中' : '未诊断';
    for (final probe in _probes) {
      if (probe.ok) continue;
      if (probe.name != 'Direct' && probe.address.isEmpty) return 'DNS异常';
      if (probe.name == 'ID Server') return 'ID Server异常';
      if (probe.name == 'Relay') return 'Relay异常';
      if (probe.name == 'API') return 'API异常';
      if (probe.name == 'Direct') return 'Direct异常';
    }
    return gFFI.serverModel.connectStatus == 1 ? '正常' : 'Server连接异常';
  }

  Widget _diagnosticSection() {
    final serverConnected = gFFI.serverModel.connectStatus == 1;
    final summary = _diagnosticSummary();
    final healthy = summary == '正常';
    return Column(
      children: [
        _kv(
          '诊断结果',
          summary,
          trailing: Icon(
            healthy ? Icons.check_circle : Icons.info_outline,
            size: 18,
            color: healthy
                ? const Color(0xFF2E9B65)
                : const Color(0xFFD9A441),
          ),
        ),
        _kv(
          'RustDesk Server',
          serverConnected ? '已连接' : '未连接 / 连接中',
          trailing: Icon(
            Icons.circle,
            size: 10,
            color: serverConnected
                ? const Color(0xFF2E9B65)
                : const Color(0xFFD9A441),
          ),
        ),
        ..._probes.map((probe) {
          final detail = probe.ok
              ? '${probe.host}:${probe.port} · ${probe.address} · ${probe.elapsedMs} ms'
              : '${probe.host}:${probe.port} · ${probe.error}';
          return _kv(
            probe.name,
            detail,
            trailing: Icon(
              probe.ok ? Icons.check_circle : Icons.error_outline,
              size: 18,
              color: probe.ok
                  ? const Color(0xFF2E9B65)
                  : const Color(0xFFD9534F),
            ),
          );
        }),
        if (_diagnosticTime != null)
          _kv(
            '诊断时间',
            _formatUnix(_diagnosticTime!.millisecondsSinceEpoch ~/ 1000),
          ),
      ],
    );
  }

  Widget _serverSection() {
    return Column(
      children: [
        _kv(
          'ID Server',
          '${_stringConfig('rendezvous', '--')}:${_intConfig('rendezvous_port', 21116)}',
        ),
        _kv(
          'Relay Server',
          '${_stringConfig('relay', '--')}:${_intConfig('relay_port', 21117)}',
        ),
        _kv(
          'API Server',
          '${_stringConfig('api', '--')}:${_intConfig('api_port', 443)}',
        ),
        _kv('Direct Port', _intConfig('direct_port', 21118).toString()),
        _kv(
          'LAN Discovery',
          _serverConfig['lan_discovery_reply'] == false
              ? '单向发现'
              : '双向发现（Cat 设备可互相发现）',
        ),
      ],
    );
  }

  Widget _updateSection() {
    final currentBuild = _updates.currentBuild;
    final availableBuild = _updates.availableBuild;

    return Column(
      children: [
        _kv(
          '当前版本',
          '${_updateState['current_version'] ?? '--'} / Build $currentBuild',
        ),
        _kv(
          'Stable 版本',
          _updateState['available_version'] == null
              ? '--'
              : '${_updateState['available_version']} / Build ${availableBuild ?? '--'}',
        ),
        _kv('更新通道', _updateState['channel']?.toString() ?? 'stable'),
        _kv('上次检查', _updates.lastCheck),
        _kv(
          '状态',
          _updates.statusText,
        ),
        _kv(
          '下载状态',
          _updateState['downloaded'] == true ? '已下载' : '未下载',
        ),
        _kv('来源', _updateState['source']?.toString() ?? '--'),
        if ((_updateState['last_error']?.toString() ?? '').isNotEmpty)
          _kv('失败原因', _updateState['last_error'].toString()),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    return SingleChildScrollView(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Wrap(
            spacing: 8,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              OutlinedButton.icon(
                onPressed: _loadingNetwork ? null : _loadNetworkInfo,
                icon: const Icon(Icons.lan_outlined, size: 18),
                label: const Text('刷新网络'),
              ),
              OutlinedButton.icon(
                onPressed: _runningDiagnostics ? null : _runDiagnostics,
                icon: _runningDiagnostics
                    ? const SizedBox(
                        width: 16,
                        height: 16,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(Icons.health_and_safety_outlined, size: 18),
                label: const Text('重新诊断'),
              ),
              if (widget.updateController == null) FilledButton.icon(
                onPressed: _checkingUpdate ? null : _updates.check,
                icon: _checkingUpdate
                    ? const SizedBox(
                        width: 16,
                        height: 16,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(Icons.system_update_alt_rounded, size: 18),
                label: const Text('检查更新'),
              ),
            ],
          ),
          const SizedBox(height: 12),
          _section('高级网络信息', Icons.lan_outlined, _networkSection()),
          _section('服务器连接详情', Icons.dns_outlined, _serverSection()),
          _section(
            '网络诊断',
            Icons.health_and_safety_outlined,
            _diagnosticSection(),
          ),
          _section('更新详情', Icons.system_update_alt_rounded, _updateSection()),
        ],
      ),
    );
  }
}
