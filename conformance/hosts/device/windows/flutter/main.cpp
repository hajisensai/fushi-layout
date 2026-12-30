#include <flutter/dart_project.h>
#include <flutter/flutter_view_controller.h>
#include <windows.h>

#include <cstdlib>
#include <iostream>

#include "utils.h"

namespace {
int RunBenchmark() {
  flutter::DartProject project(L"data");
  project.set_dart_entrypoint_arguments(GetCommandLineArguments());

  // Flutter 的子窗口最初挂在 HWND_MESSAGE 下，保持此状态，无需创建顶层窗口或设置焦点。
  flutter::FlutterViewController controller(880, 1240, project);
  if (!controller.engine() || !controller.view()) {
    std::cerr << "Flutter controller unavailable\n";
    return EXIT_FAILURE;
  }
  // Dart 自行检查和关闭会话。引擎未能启动或消息循环提前结束也必须报错。
  const auto timeout = ::SetTimer(nullptr, 0, 240000, nullptr);
  if (!timeout) return EXIT_FAILURE;
  MSG message{};
  while (::GetMessage(&message, nullptr, 0, 0) > 0) {
    if (message.message == WM_TIMER && !message.hwnd && message.wParam == timeout) {
      std::cerr << "Flutter benchmark timeout\n";
      break;
    }
    ::TranslateMessage(&message);
    ::DispatchMessage(&message);
  }
  ::KillTimer(nullptr, timeout);
  return EXIT_FAILURE;
}
}  // namespace

int APIENTRY wWinMain(HINSTANCE, HINSTANCE, wchar_t*, int) {
  if (FAILED(::CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED))) return EXIT_FAILURE;
  const int result = RunBenchmark();
  ::CoUninitialize();
  return result;
}
