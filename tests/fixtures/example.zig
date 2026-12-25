const std = @import("std");

pub fn bump(n: i32) i32 {
    return n + 1;
}

test "bump" {
    try std.testing.expectEqual(@as(i32, 2), bump(1));
}
