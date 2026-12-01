#include <memory>
#include <utility>
#include "ara/AraInterface.h"
#include "tonband/src/modules/ara.rs.h"

AraDocumentController::~AraDocumentController() {
    delete rust_controller;
    rust_controller = nullptr;
}

AraDocumentControllerInterfaceWrapper::AraDocumentControllerInterfaceWrapper(
    rust::Box<RustAraDocumentControllerInterface> impl)
    : rust_impl(std::move(impl)) {}

AraDocumentControllerInterfaceWrapper::~AraDocumentControllerInterfaceWrapper() = default;

rust::Slice<const float> request_audio_data(const AraDocumentController& controller, uint64_t source_id, uint64_t start_sample, uint64_t len) {
    if (controller.rust_controller) {
        return (*controller.rust_controller)->get_audio_samples(source_id, start_sample, len);
    }
    return rust::Slice<const float>();
}

void process_audio_data(const AraDocumentController& controller, uint64_t source_id, uint64_t start_sample, uint64_t len) {
    if (controller.rust_controller) {
        auto samples = (*controller.rust_controller)->get_audio_samples(source_id, start_sample, len);
        float sum = 0;
        for (auto s : samples) {
            sum += s;
        }
        (void)sum;
    }
}

void set_rust_controller_owned(AraDocumentController& controller, rust::Box<RustAraDocumentController> rust_controller) {
    delete controller.rust_controller;
    controller.rust_controller = new rust::Box<RustAraDocumentController>(std::move(rust_controller));
}

void notify_audio_modification(AraDocumentControllerInterface& interface) {
    interface.notify_audio_modification();
}

void request_analysis(AraDocumentControllerInterface& interface) {
    interface.request_analysis();
}

std::unique_ptr<AraDocumentController> create_document_controller() {
    return std::make_unique<AraDocumentController>();
}

void AraDocumentControllerInterfaceWrapper::notify_audio_modification() {
    rust_impl->notify_audio_modification();
}

void AraDocumentControllerInterfaceWrapper::request_analysis() {
    rust_impl->request_analysis();
}

std::unique_ptr<AraDocumentControllerInterfaceWrapper> create_rust_interface_wrapper_owned(
    rust::Box<RustAraDocumentControllerInterface> rust_impl) {
    return std::make_unique<AraDocumentControllerInterfaceWrapper>(std::move(rust_impl));
}

void test_call_notify(AraDocumentControllerInterface& interface) {
    interface.notify_audio_modification();
}

void test_call_notify_wrapper(AraDocumentControllerInterfaceWrapper& wrapper) {
    wrapper.notify_audio_modification();
}

void test_call_analysis_wrapper(AraDocumentControllerInterfaceWrapper& wrapper) {
    wrapper.request_analysis();
}
