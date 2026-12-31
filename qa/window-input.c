// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

#include <X11/Xlib.h>
#include <X11/extensions/XTest.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv) {
    Display *d = XOpenDisplay(NULL);
    if (!d || argc < 2) return 1;
    for (int i = 1; i < argc;) {
        const char *op = argv[i++];
        if (!strcmp(op, "key") || !strcmp(op, "down") || !strcmp(op, "up")) {
            if (i >= argc) return 2;
            KeyCode code = XKeysymToKeycode(d, XStringToKeysym(argv[i++]));
            if (!code) return 2;
            if (strcmp(op, "up")) XTestFakeKeyEvent(d, code, True, 0);
            if (strcmp(op, "down")) XTestFakeKeyEvent(d, code, False, 0);
        } else if (!strcmp(op, "press") || !strcmp(op, "release")) {
            XTestFakeButtonEvent(d, 1, !strcmp(op, "press"), 0);
        } else if (!strcmp(op, "move") || !strcmp(op, "click") || !strcmp(op, "right")) {
            if (i + 1 >= argc) return 2;
            int x = atoi(argv[i++]), y = atoi(argv[i++]);
            XTestFakeMotionEvent(d, -1, x, y, 0);
            if (strcmp(op, "move")) {
                int button = !strcmp(op, "right") ? 3 : 1;
                XTestFakeButtonEvent(d, button, True, 0);
                XTestFakeButtonEvent(d, button, False, 0);
            }
        } else return 2;
        XSync(d, False);
        usleep(65000);
    }
    XCloseDisplay(d);
    return 0;
}
