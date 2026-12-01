#include <cstdint>
#include <cstddef>
#include <iostream>

// Mock user callback that FuzzTest would provide in compatibility mode
// or that we use to test the driver.
extern "C" int MockUserCb(const uint8_t* data, size_t size) {
  std::cout << "MockUserCb called with " << size << " bytes." << std::endl;
  if (size > 0) {
      std::cout << "First byte: " << (int)data[0] << std::endl;
  }
  return 0;
}

// The entry point that we implemented in Rust
extern "C" int LLVMFuzzerRunDriver(int *argc, char ***argv, int (*UserCb)(const uint8_t *Data, size_t Size));

int main(int argc, char** argv) {
  std::cout << "C++ main calling LLVMFuzzerRunDriver" << std::endl;
  return LLVMFuzzerRunDriver(&argc, &argv, MockUserCb);
}
