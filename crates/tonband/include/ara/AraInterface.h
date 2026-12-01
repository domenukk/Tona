#pragma once

#include <cstdint>
#include <memory>
#include "rust/cxx.h"

struct RustAraDocumentController;
struct RustAraDocumentControllerInterface;

class AraDocumentControllerInterface {
public:
    virtual ~AraDocumentControllerInterface() = default;
    virtual void notify_audio_modification() = 0;
    virtual void request_analysis() = 0;
};

// Wrapper owning a `rust::Box<RustAraDocumentControllerInterface>` so dropping the caller's
// Rust handle never leaves a dangling pointer in C++.
class AraDocumentControllerInterfaceWrapper : public AraDocumentControllerInterface {
    rust::Box<RustAraDocumentControllerInterface> rust_impl;
public:
    explicit AraDocumentControllerInterfaceWrapper(rust::Box<RustAraDocumentControllerInterface> impl);
    ~AraDocumentControllerInterfaceWrapper() override;
    void notify_audio_modification() override;
    void request_analysis() override;
};

// Minimal ARA 2 controller owning an optional `rust::Box<RustAraDocumentController>`.
struct AraDocumentController {
    void* handle = nullptr;
    AraDocumentControllerInterface* interface = nullptr;
    rust::Box<RustAraDocumentController>* rust_controller = nullptr;
    AraDocumentController() = default;
    ~AraDocumentController();
    AraDocumentController(const AraDocumentController&) = delete;
    AraDocumentController& operator=(const AraDocumentController&) = delete;
};

// Declared for cxx bridge
rust::Slice<const float> request_audio_data(const AraDocumentController& controller, uint64_t source_id, uint64_t start_sample, uint64_t len);
void process_audio_data(const AraDocumentController& controller, uint64_t source_id, uint64_t start_sample, uint64_t len);
void set_rust_controller_owned(AraDocumentController& controller, rust::Box<RustAraDocumentController> rust_controller);
std::unique_ptr<AraDocumentController> create_document_controller();
void notify_audio_modification(AraDocumentControllerInterface& interface);
void request_analysis(AraDocumentControllerInterface& interface);

// Helper functions for testing
std::unique_ptr<AraDocumentControllerInterfaceWrapper> create_rust_interface_wrapper_owned(rust::Box<RustAraDocumentControllerInterface> rust_impl);
void test_call_notify(AraDocumentControllerInterface& interface);
void test_call_notify_wrapper(AraDocumentControllerInterfaceWrapper& wrapper);
void test_call_analysis_wrapper(AraDocumentControllerInterfaceWrapper& wrapper);
