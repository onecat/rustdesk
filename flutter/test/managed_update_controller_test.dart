import 'package:flutter_hbb/desktop/managed/managed_update_controller.dart';
import 'package:flutter_hbb/generated_bridge.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_test/flutter_test.dart';

class _Binding extends Fake implements RustdeskImpl {
  String state = '{}';

  @override
  Future<String> mainGetCommon({required String key, dynamic hint}) async =>
      state;
}

void main() {
  test('Malformed cached fields do not break the update display', () async {
    final binding = _Binding();
    platformFFI.setBindingForTesting(binding);
    final controller = ManagedUpdateController();
    addTearDown(controller.dispose);

    binding.state = '{"current_build":"1029","available_build":-1,'
        '"last_check_unix_ms":8640000000000001,"last_check_unix":"bad"}';
    expect(await controller.load(), isTrue);
    expect(controller.currentBuild, 0);
    expect(controller.availableBuild, isNull);
    expect(controller.lastCheck, '尚未检查');

    binding.state = '{"current_build":1029,"available_build":1030,'
        '"last_check_unix":1700000000,"last_result":"install-failed"}';
    expect(await controller.load(), isTrue);
    expect(controller.lastCheck, startsWith('2023-11-'));
    expect(controller.statusText, '安装失败');
    expect(controller.hasError, isTrue);

    binding.state = '[]';
    expect(await controller.load(), isFalse);
    expect(controller.statusText, '安装失败');
  });
}
