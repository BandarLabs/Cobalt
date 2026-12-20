#!/bin/sh
[ "$1" = "--qt6-pilot" ] && [ "$#" = 1 ] &&
    [ "$KOBO_PRESENT_UNLOCK" = OWNER_ATTENDED_PANEL_SESSION ] &&
    [ "$KOBO_IDLE_SECONDS" = 120 ] && [ "$KOBO_SESSION_SECONDS" = 300 ] &&
    [ -z "$PILOT_TEST" ] && echo "fixture launched"
