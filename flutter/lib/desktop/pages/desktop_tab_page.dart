import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/desktop/pages/desktop_home_page.dart';
import 'package:flutter_hbb/desktop/managed/managed_entry_visibility.dart';
import 'package:flutter_hbb/desktop/pages/desktop_setting_page.dart';
import 'package:flutter_hbb/desktop/widgets/tabbar_widget.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/models/state_model.dart';
import 'package:get/get.dart';
import 'package:window_manager/window_manager.dart';
// import 'package:flutter/services.dart';

import '../../common/shared_state.dart';

class DesktopTabPage extends StatefulWidget {
  const DesktopTabPage({Key? key}) : super(key: key);

  @override
  State<DesktopTabPage> createState() => _DesktopTabPageState();

  static bool _settingsVerificationInProgress = false;

  static Future<bool> _verifySettingsPassword() async {
    // This overlay uses a fixed tag. Never let a second click replace the
    // active dialog or let a late native reply complete a dismissed dialog.
    if (_settingsVerificationInProgress) return false;
    _settingsVerificationInProgress = true;
    final controller = TextEditingController();
    String errorText = '';
    bool busy = false;
    bool closed = false;
    try {
      final result = await gFFI.dialogManager.show<bool>(
        (setState, close, context) {
          void finish(bool result) {
            if (closed) return;
            closed = true;
            close(result);
          }

          Future<void> submit() async {
            if (closed || busy) return;
            final password = controller.text;
            if (password.isEmpty) {
              setState(() {
                errorText = translate('Password Required');
              });
              return;
            }
            setState(() {
              busy = true;
              errorText = '';
            });
            bool ok = false;
            try {
              ok = await bind.mainVerifyManagedPassword(password: password);
            } catch (_) {
              // An exception is a failed authentication attempt.
            }
            if (closed) return;
            controller.clear();
            if (ok) {
              finish(true);
            } else {
              setState(() {
                busy = false;
                errorText = translate('Wrong Password');
              });
            }
          }

          return CustomAlertDialog(
            title: Row(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Icon(Icons.lock_outline, color: MyTheme.accent),
                Text(translate('Settings')).paddingOnly(left: 10),
              ],
            ),
            content: ConstrainedBox(
              constraints: const BoxConstraints(minWidth: 420),
              child: TextField(
                controller: controller,
                obscureText: true,
                autofocus: true,
                enabled: !busy,
                decoration: InputDecoration(
                  labelText: translate('Password'),
                  errorText: errorText.isEmpty ? null : errorText,
                ),
                onChanged: (_) {
                  if (!closed && errorText.isNotEmpty) {
                    setState(() {
                      errorText = '';
                    });
                  }
                },
                onSubmitted: (_) => submit(),
              ).workaroundFreezeLinuxMint(),
            ),
            actions: [
              dialogButton(
                'Cancel',
                onPressed: () => finish(false),
                isOutline: true,
              ),
              dialogButton('OK', onPressed: submit),
            ],
            onSubmit: submit,
            onCancel: () => finish(false),
          );
        },
        clickMaskDismiss: false,
        backDismiss: true,
        tag: 'managed-settings-password',
      );
      return result == true;
    } catch (_) {
      return false;
    } finally {
      closed = true;
      controller.dispose();
      _settingsVerificationInProgress = false;
    }
  }

  static Future<void> onAddSetting(
      {SettingsTabKey initialPage = SettingsTabKey.general,
      bool Function()? entryStillVisible}) async {
    if (entryStillVisible != null && !entryStillVisible()) return;
    if (!await _verifySettingsPassword() ||
        (entryStillVisible != null && !entryStillVisible())) {
      return;
    }
    try {
      DesktopTabController tabController = Get.find<DesktopTabController>();
      tabController.add(TabInfo(
          key: kTabLabelSettingPage,
          label: kTabLabelSettingPage,
          selectedIcon: Icons.build_sharp,
          unselectedIcon: Icons.build_outlined,
          page: DesktopSettingPage(
            key: const ValueKey(kTabLabelSettingPage),
            initialTabkey: initialPage,
          )));
    } catch (e) {
      debugPrintStack(label: '$e');
    }
  }
}

class _DesktopTabPageState extends State<DesktopTabPage> with WindowListener {
  final tabController = DesktopTabController(tabType: DesktopTabType.main);
  final _managedEntries = ManagedEntryVisibility();

  void _onManagedEntryVisibilityChanged() {
    if (_managedEntries.visible) return;
    // Do not leave an open settings tab visible after the ordinary entry
    // is hidden or management mode locks.
    final index = tabController.state.value.tabs
        .indexWhere((tab) => tab.key == kTabLabelSettingPage);
    if (index >= 0) tabController.remove(index);
  }

  @override
  void onWindowClose() {
    if (isWindows) _managedEntries.reset(preserveAdmin: true);
  }

  _DesktopTabPageState() {
    RemoteCountState.init();
    Get.put<DesktopTabController>(tabController);
    tabController.add(TabInfo(
        key: kTabLabelHomePage,
        label: kTabLabelHomePage,
        selectedIcon: Icons.home_sharp,
        unselectedIcon: Icons.home_outlined,
        closable: false,
        page: DesktopHomePage(
          key: const ValueKey(kTabLabelHomePage),
          managedEntries: _managedEntries,
        )));
    if (!isWindows && bind.isIncomingOnly()) {
      tabController.onSelected = (key) {
        if (key == kTabLabelHomePage) {
          windowManager.setSize(getIncomingOnlyHomeSize());
          setResizable(false);
        } else {
          windowManager.setSize(getIncomingOnlySettingsSize());
          setResizable(true);
        }
      };
    }
  }

  @override
  void initState() {
    super.initState();
    // HardwareKeyboard.instance.addHandler(_handleKeyEvent);
    if (isWindows) {
      _managedEntries.addListener(_onManagedEntryVisibilityChanged);
      windowManager.addListener(this);
    }
  }

  /*
  bool _handleKeyEvent(KeyEvent event) {
    if (!mouseIn && event is KeyDownEvent) {
      print('key down: ${event.logicalKey}');
      shouldBeBlocked(_block, canBeBlocked);
    }
    return false; // allow it to propagate
  }
  */

  @override
  void dispose() {
    // HardwareKeyboard.instance.removeHandler(_handleKeyEvent);
    if (isWindows) {
      windowManager.removeListener(this);
      _managedEntries.removeListener(_onManagedEntryVisibilityChanged);
    }
    _managedEntries.dispose();
    Get.delete<DesktopTabController>();

    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final tabWidget = Container(
        child: Scaffold(
            backgroundColor: Theme.of(context).colorScheme.background,
            body: DesktopTab(
              controller: tabController,
              showMaximize: !isWindows,
              tail: AnimatedBuilder(
                animation: _managedEntries,
                builder: (context, _) => Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (isWindows && _managedEntries.visible)
                      ActionIcon(
                        key: const ValueKey('managed-admin-action'),
                        message: _managedEntries.isAdminUnlocked
                            ? '锁定管理模式'
                            : '管理模式',
                        icon: _managedEntries.isAdminUnlocked
                            ? Icons.lock_open_rounded
                            : Icons.lock_rounded,
                        onTap: () {
                          if (bind.mainIsWindowsSessionLocked()) {
                            return;
                          }
                          if (!_managedEntries.isAdminUnlocked &&
                              tabController.state.value.selected != 0) {
                            tabController.jumpToByKey(kTabLabelHomePage);
                          }
                          _managedEntries.requestAdminAction();
                        },
                      ),
                    if (!bind.isIncomingOnly() &&
                        !bind.isDisableSettings() &&
                        (!isWindows || _managedEntries.visible))
                      ActionIcon(
                        key: const ValueKey('managed-settings-action'),
                        message: 'Settings',
                        icon: IconFont.menu,
                        onTap: () {
                          if (!isWindows) {
                            DesktopTabPage.onAddSetting();
                            return;
                          }
                          final generation = _managedEntries.generation;
                          DesktopTabPage.onAddSetting(entryStillVisible: () =>
                              mounted && _managedEntries.visible &&
                              _managedEntries.generation == generation &&
                              !bind.mainIsWindowsSessionLocked() &&
                              !bind.isIncomingOnly() &&
                              !bind.isDisableSettings());
                        },
                        isClose: false,
                      ),
                  ],
                ),
              ),
            )));
    return isWindows || isMacOS || kUseCompatibleUiMode
        ? tabWidget
        : Obx(
            () => DragToResizeArea(
              resizeEdgeSize: stateGlobal.resizeEdgeSize.value,
              enableResizeEdges: windowManagerEnableResizeEdges,
              child: tabWidget,
            ),
          );
  }
}
