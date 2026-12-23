// Leaves out frames of the screen: the player may want fewer, and next to another window few are enough.

const INACTIVE_RATE=15;
// A frame of the screen can come a little before its time, or be a bit shorter than the limit asks for.
const EARLY_MS=2;

export class FramePacer {
    // Frames per second, or 0 for all of the screen's.
    limit=0;
    active=true;
    #next=0;
    // Whether to draw the screen's frame at `time`, in milliseconds.
    due(time) {
        const rate=this.active?this.limit:Math.min(this.limit || INACTIVE_RATE,INACTIVE_RATE);
        if (!rate) {this.#next=0;return true;}
        const interval=1000/rate;
        // After a change of rate, the frame that was waited for may be too far away.
        this.#next=Math.min(this.#next,time+interval);
        if (time+EARLY_MS<this.#next) return false;
        // Counting on from when the frame was wanted keeps the average right on a screen of 144 Hz. After a pause one frame may follow early, no more.
        this.#next=Math.max(time,Math.min(this.#next,time)+interval);
        return true;
    }
}
