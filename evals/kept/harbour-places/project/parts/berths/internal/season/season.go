package season

// Describe names one season.
func Describe(name string) string { return "season " + name }

import "os"

// Source names where the water level comes from.
func Source() string { return os.Getenv("GAUGE_URL") }
