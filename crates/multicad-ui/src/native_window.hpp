#pragma once
#include <cstddef>
#include <cstdint>
#include "rust/cxx.h"
namespace multicad::window {
struct NativeTouchFrame;
NativeTouchFrame poll_trackpad(std::size_t view) noexcept;
bool trackpad_contract_test() noexcept;
bool position_buttons(std::size_t view, double header_height) noexcept;
// 0 installed, 1 wrong thread, 2 no window, 3 no delegate, 4 foreign Quit
// implementation, 5 runtime installation failure.
std::uint8_t install_quit_guard(std::size_t view) noexcept;
std::size_t window_identity(std::size_t view) noexcept;
bool quit_guard_contract_test() noexcept;
// Replaces AppKit's open-documents handler once the application starts launching.
void observe_open_documents() noexcept;
rust::Vec<rust::String> take_opened_documents() noexcept;
bool open_documents_contract_test() noexcept;
rust::String preferred_language() noexcept;
void localize_menu(bool german, rust::Str about, rust::Str services, rust::Str hide,
                   rust::Str hide_others, rust::Str show_all, rust::Str quit) noexcept;
}
