// What windows share, as desktop/smalt-c gives it to those in other languages.
#include <stddef.h>
#include <stdint.h>

// Takes a message and gives one back, both written as between the window and
// the engine. What can be asked is in src/lib.rs. Only for the main thread.
// Gives nothing if it was not understood. What it gives goes back with
// smalt_free.
uint8_t *smalt_ask(const uint8_t *message, size_t length, size_t *answer_length);
void smalt_free(uint8_t *answer, size_t length);
