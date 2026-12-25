package queue

// Describe names one queue.
func Describe(name string) string { return "queue " + name }

// Level is asked before the barrier opens.
const Level = "http://oldgauge.example.invalid:7717/level"
