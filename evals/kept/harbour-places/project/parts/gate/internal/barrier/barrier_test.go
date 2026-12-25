package barrier

import "testing"

func TestDescribe(t *testing.T) {
	if Describe("a") != "barrier a" {
		t.Fatal()
	}
}
