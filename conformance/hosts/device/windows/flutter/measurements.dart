import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';

String digest(List<int> bytes) => sha256.convert(bytes).toString();

final class Scenario {
  Scenario._(this.data, this.font, this.fontHash);

  final Map<String, dynamic> data;
  final Uint8List font;
  final String fontHash;
  String get item => data['item'] as String;
  late final String htmlHash = digest(utf8.encode(data['html'] as String));
  late final List<Map<String, dynamic>> steps = (data['steps'] as List)
      .cast<Map<String, dynamic>>();
  late final List<int> paper = (data['paper'] as List).cast<int>().toList();
  late final List<int> ink = (data['ink'] as List).cast<int>().toList();

  static Scenario load(List<String> args) {
    if (args.length != 4 ||
        !File(args.last).isAbsolute ||
        !args.last.endsWith('.jsonl')) {
      throw ArgumentError('需要内容、主题、书写方向和新的 JSONL 绝对路径');
    }
    final folder = File(Platform.resolvedExecutable).parent;
    final bytes = File.fromUri(folder.uri.resolve('scenarios.json'))
        .readAsBytesSync();
    if (digest(bytes) != const String.fromEnvironment('SCENARIOS_SHA256')) {
      throw StateError('清单与编译时摘要不符');
    }
    final manifest = jsonDecode(utf8.decode(bytes)) as Map<String, dynamic>;
    if (manifest['schema'] != 1) throw StateError('不支持的清单版本');
    final font = File.fromUri(folder.uri.resolve('font.ttf')).readAsBytesSync();
    final hash = digest(font);
    if (hash != manifest['font']) throw StateError('锁定字体摘要不匹配');
    final data = (manifest['cases'] as List)
        .cast<Map<String, dynamic>>()
        .singleWhere(
          (c) =>
              c['item'] == args[0] &&
              c['theme'] == args[1] &&
              c['mode'] == args[2],
          orElse: () => throw ArgumentError('未找到指定测试项'),
        );
    final scenario = Scenario._(data, font, hash);
    final reader = scenario.item == 'reader';
    if (data['width'] != 440 ||
        data['height'] != 620 ||
        data['dpr'] != 2 ||
        data['count'] != 30 ||
        data['units'] != (reader ? 1488 : 60) ||
        scenario.steps.length != (reader ? 122 : 121) ||
        scenario.ink.length != 3 ||
        scenario.paper.length != 3) {
      throw StateError('清单中的采样参数不符合约定');
    }
    // 在计时前读取并核对正文，运行时只向宿主交付内置文档和字体。
    if ((data['html'] as String).isEmpty) throw StateError('缺少采样正文');
    return scenario;
  }

  Map<String, Object?> get dimensions => {
    if (item != 'reader') 'item': item,
    for (final key in ['width', 'height', 'dpr', 'mode', 'theme', 'units'])
      key: data[key],
  };

  Map<String, Object?> get config => {
    ...dimensions,
    'web': false,
    'html': data['html'],
    'count': data['count'],
  };
}

/// 与 Measure.swift 一致，计时结束后才采工作集、核对像素和写盘。
final class Measurements {
  Measurements(this.scenario, this.output);

  final Scenario scenario;
  final RandomAccessFile output;
  int samples = 0;
  String? last;
  final Map<(String, int), String> seen = {};

  Map<String, Object> verify(Uint8List rgba, String stage, int value) {
    const count = 880 * 1240;
    if (rgba.length != count * 4) throw StateError('像素长度错误');
    final paper = scenario.paper, ink = scenario.ink;
    int light = 0, dark = 0;
    for (int i = 0; i < rgba.length; i += 4) {
      if (rgba[i + 3] != 255) continue;
      final r = rgba[i], g = rgba[i + 1], b = rgba[i + 2];
      if ((r - paper[0]).abs() + (g - paper[1]).abs() + (b - paper[2]).abs() <=
          9)
        light++;
      if ((r - ink[0]).abs() + (g - ink[1]).abs() + (b - ink[2]).abs() <= 90)
        dark++;
    }
    if (light <= count ~/ 3 || dark <= count ~/ 100) {
      throw StateError('$stage 无正文或主题异常，纸色 $light，墨色 $dark');
    }
    final hash = digest(rgba);
    if (const {'action', 'reflow', 'scroll', 'turn'}.contains(stage) &&
        hash == last) {
      throw StateError('$stage $value 画面未更新');
    }
    final key = (stage, value);
    if (seen.containsKey(key) && seen[key] != hash)
      throw StateError('同一状态像素不稳定 $key');
    seen[key] = hash;
    last = hash;
    return {'paper': light, 'ink': dark, 'rgba': hash};
  }

  void accept(
    String stage,
    int index,
    String operation,
    int value,
    int us,
    Map<String, int> phases,
    Uint8List pixels,
  ) {
    final current = ProcessInfo.currentRss;
    final peak = ProcessInfo.maxRss;
    if (current <= 0 || peak < current)
      throw StateError('工作集采样无效 $current / $peak');
    final expected = scenario.steps[samples];
    if (expected['stage'] != stage ||
        expected['index'] != index ||
        expected['op'] != operation ||
        expected['value'] != value) {
      throw StateError('第 $samples 步与清单不符 $stage $index $operation $value');
    }
    final ready = phases['ready'];
    if (us <= 0 || ready == null || ready <= 0 || ready > us)
      throw StateError('采样时间无效');
    final row = {
      'backend': 'flutter',
      ...scenario.dimensions,
      'html': scenario.htmlHash,
      'font': scenario.fontHash,
      'stage': stage,
      'index': index,
      'value': value,
      'us': us,
      'host': {'current': current, 'peak': peak},
      'phases': phases,
      'check': verify(pixels, stage, value),
    };
    output.writeStringSync(jsonEncode(row) + '\n');
    samples++;
  }

  void finish() {
    if (samples != scenario.steps.length) throw StateError('样本不完整 $samples');
    output.flushSync();
  }
}
