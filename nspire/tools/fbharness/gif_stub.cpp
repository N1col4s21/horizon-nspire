// The harness takes PNG shots instead; the gif-h submodule isn't checked out.
#include "core/gif.h"

bool gif_start_recording(const char *, unsigned int) { return false; }
void gif_new_frame() {}
bool gif_stop_recording() { return false; }
